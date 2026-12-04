use hangar_api::AppState;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    App, AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder, Window,
    WindowEvent, Wry,
};

const QUICK_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
// A full reconciliation is a safety net for deep creations whose parent was not
// in the focused metadata probe. It must not become the resident app's normal
// duty cycle: one least-recent root every six hours is progressive without
// chaining heavyweight scans all day.
const COMPLETE_REFRESH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseRequest {
    request_id: u64,
    quit: bool,
}

/// What the window receives with a close request (`resident-close-requested`):
/// the request, and whether a Windows question is open right now. That fact is
/// read when the event is sent, never stored with the request, so a request
/// delivered again after a reload carries the current state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseRequestEvent {
    request_id: u64,
    quit: bool,
    native_question_open: bool,
}

impl CloseRequest {
    fn event_with(self, native_question_open: bool) -> CloseRequestEvent {
        CloseRequestEvent {
            request_id: self.request_id,
            quit: self.quit,
            native_question_open,
        }
    }

    /// The event for this request, with the native-question fact read now.
    pub fn event(self) -> CloseRequestEvent {
        self.event_with(crate::native_destructive_confirmation::native_question_open())
    }
}

/// Where the main window was when it was last closed (to the tray or on full
/// quit), so opening Code Hangar again puts it back there, maximised again
/// when it was. Sizes and positions are physical pixels; persisted as plain
/// numbers in `window-placement.json` (no paths or user data).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct WindowPlacement {
    #[serde(default)]
    maximized: bool,
    /// The last normal (not maximised, not minimised) bounds seen before close.
    #[serde(default)]
    bounds: Option<WindowBounds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct WindowBounds {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

const WINDOW_PLACEMENT_FILE: &str = "window-placement.json";
const MAX_WINDOW_PLACEMENT_BYTES: u64 = 4096;
const MAX_WINDOW_DIMENSION: u32 = 16_384;
const MAX_WINDOW_COORD_ABS: i32 = 65_536;
static PLACEMENT_TEMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl WindowPlacement {
    fn open_plain_single_link_readonly(path: &std::path::Path) -> Option<std::fs::File> {
        use std::fs::OpenOptions;
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
            };
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        let file = opts.open(path).ok()?;
        if !Self::handle_is_plain_single_link_file(&file, MAX_WINDOW_PLACEMENT_BYTES) {
            return None;
        }
        Some(file)
    }

    #[cfg(windows)]
    fn handle_is_plain_single_link_file(file: &std::fs::File, max_bytes: u64) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
        };
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: `file` holds an open handle and `info` is valid writable memory.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
            return false;
        }
        let forbidden = FILE_ATTRIBUTE_DIRECTORY
            | FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN;
        if info.dwFileAttributes & forbidden != 0 || info.nNumberOfLinks != 1 {
            return false;
        }
        let size = ((info.nFileSizeHigh as u64) << 32) | (info.nFileSizeLow as u64);
        size <= max_bytes
    }

    #[cfg(not(windows))]
    fn handle_is_plain_single_link_file(file: &std::fs::File, max_bytes: u64) -> bool {
        file.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= max_bytes)
    }

    fn target_safe_to_replace(target: &std::path::Path) -> bool {
        match std::fs::symlink_metadata(target) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
            Ok(_) => Self::open_plain_single_link_readonly(target).is_some(),
        }
    }

    fn load_from_dir(data_dir: &std::path::Path) -> Self {
        use std::io::Read;
        let path = data_dir.join(WINDOW_PLACEMENT_FILE);
        let Some(file) = Self::open_plain_single_link_readonly(&path) else {
            return Self::default();
        };
        let mut bytes = Vec::new();
        if file
            .take(MAX_WINDOW_PLACEMENT_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_WINDOW_PLACEMENT_BYTES
        {
            return Self::default();
        }
        let Ok(mut parsed) = serde_json::from_slice::<Self>(&bytes) else {
            return Self::default();
        };
        if let Some(bounds) = parsed.bounds {
            if !bounds.sane() {
                parsed.bounds = None;
            }
        }
        parsed
    }

    fn save_to_dir(self, data_dir: &std::path::Path) {
        use std::fs::OpenOptions;
        use std::io::Write;
        let Ok(bytes) = serde_json::to_vec(&self) else {
            return;
        };
        if bytes.len() as u64 > MAX_WINDOW_PLACEMENT_BYTES {
            return;
        }
        let target = data_dir.join(WINDOW_PLACEMENT_FILE);
        if !Self::target_safe_to_replace(&target) {
            return;
        }
        let seq = PLACEMENT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = data_dir.join(format!(
            "{WINDOW_PLACEMENT_FILE}.{}-{}.tmp",
            std::process::id(),
            seq
        ));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::{
                FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
            };
            opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL);
        }
        let Ok(mut file) = opts.open(&tmp) else {
            return;
        };
        if file.write_all(&bytes).is_err() || file.sync_all().is_err() {
            drop(file);
            let _ = std::fs::remove_file(&tmp);
            return;
        }
        drop(file);
        // Never fall back to `std::fs::write(&target, ...)` — refuse and discard temp if
        // `target` was replaced or rename failed.
        if !Self::target_safe_to_replace(&target) || std::fs::rename(&tmp, &target).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    /// What a close leaves to remember. A maximised window keeps the normal
    /// bounds remembered before (its own are the screen's); a minimised one
    /// changes nothing (Windows reports it far off screen).
    fn after_close(self, maximized: bool, minimized: bool, bounds: Option<WindowBounds>) -> Self {
        if minimized {
            return self;
        }
        Self {
            maximized,
            bounds: if maximized {
                self.bounds
            } else {
                bounds
                    .filter(|bounds| bounds.width > 0 && bounds.height > 0)
                    .or(self.bounds)
            },
        }
    }
}

impl WindowBounds {
    fn sane(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width <= MAX_WINDOW_DIMENSION
            && self.height <= MAX_WINDOW_DIMENSION
            && self.x.unsigned_abs() <= MAX_WINDOW_COORD_ABS as u32
            && self.y.unsigned_abs() <= MAX_WINDOW_COORD_ABS as u32
    }

    /// Whether enough of the window would be on one of `monitors` (each
    /// `(x, y, width, height)`) to grab it: at least 100×50 pixels of its top
    /// part. A monitor unplugged since then never strands it off screen.
    fn reachable_on(&self, monitors: &[(i32, i32, u32, u32)]) -> bool {
        if !self.sane() {
            return false;
        }
        let top = (
            i64::from(self.x),
            i64::from(self.y),
            i64::from(self.x) + i64::from(self.width),
            i64::from(self.y) + 50,
        );
        monitors.iter().any(|&(x, y, width, height)| {
            let (left, upper) = (i64::from(x), i64::from(y));
            let (right, lower) = (left + i64::from(width), upper + i64::from(height));
            let overlap_x = top.2.min(right) - top.0.max(left);
            let overlap_y = top.3.min(lower) - top.1.max(upper);
            overlap_x >= 100 && overlap_y >= 50
        })
    }
}

#[derive(Default)]
struct CloseHandshake {
    frontend_ready: bool,
    next_request_id: u64,
    pending: Option<CloseRequest>,
}

enum CloseDecision {
    CloseNow,
    Waiting,
    Ask(CloseRequest),
}

impl CloseHandshake {
    fn mark_frontend_ready(&mut self) -> Option<CloseRequest> {
        self.frontend_ready = true;
        // Listener replacement/reload does not approve or replace an earlier
        // close request. Deliver the same intent to the newly ready frontend.
        self.pending
    }

    fn request(&mut self, quit: bool) -> CloseDecision {
        if !self.frontend_ready {
            return CloseDecision::CloseNow;
        }
        if self.pending.is_some() {
            // Repeated clicks never upgrade an already displayed window-close
            // question into process exit without another explicit decision.
            return CloseDecision::Waiting;
        }
        self.next_request_id += 1;
        let request = CloseRequest {
            request_id: self.next_request_id,
            quit,
        };
        self.pending = Some(request);
        CloseDecision::Ask(request)
    }

    fn respond(&mut self, request_id: u64, allow: bool) -> Result<Option<bool>, String> {
        let request = self
            .pending
            .filter(|request| request.request_id == request_id)
            .ok_or_else(|| {
                "That close request is out of date. Try closing Code Hangar again.".to_string()
            })?;
        self.pending = None;
        Ok(allow.then_some(request.quit))
    }

    fn forget_frontend(&mut self) {
        self.frontend_ready = false;
        self.pending = None;
    }
}

/// How often AI apps, all of them together, may bring the window up: once every 30 s. Any
/// other raise in that time only flashes the window's taskbar button or shows a notice.
#[cfg(feature = "agent_automation")]
const AI_RAISE_EVERY: Duration = Duration::from_secs(30);
/// After the person closes or minimizes the window, an app that brought it up can't bring it
/// back for 2 minutes: its raises only flash or notify.
#[cfg(feature = "agent_automation")]
const AI_RAISE_HELD_BACK: Duration = Duration::from_secs(120);
/// At most this many apps are remembered (the oldest forgotten first).
#[cfg(feature = "agent_automation")]
const MOST_AI_RAISE_APPS: usize = 64;

/// What an AI app's wish to bring the window up comes to.
#[cfg(feature = "agent_automation")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AiRaise {
    /// The window comes up, without taking the keyboard from what the person is using.
    Show,
    /// Only the taskbar button flashes, or a notice says what waits.
    FlashOnly,
}

/// The limits on AI apps bringing the window up (owner review, 7 Nov 2026): one raise every
/// 30 s across all apps, and none for 2 minutes by an app whose raise the person just put
/// away. The person's own opening (the icon near the clock, a notice, Open with Code Hangar)
/// never goes through here.
#[cfg(feature = "agent_automation")]
#[derive(Default)]
struct AiRaiseGate {
    last_raise: Option<Instant>,
    /// Apps that brought the window up since the person last put it away.
    raised_by: Vec<i64>,
    /// Apps held back, and since when.
    held_back: Vec<(i64, Instant)>,
}

#[cfg(feature = "agent_automation")]
impl AiRaiseGate {
    /// An app (`None`: one not named) wants the window up now.
    fn decide(&mut self, now: Instant, agent_id: Option<i64>) -> AiRaise {
        let Some(agent_id) = agent_id else {
            return AiRaise::FlashOnly;
        };
        self.held_back
            .retain(|(_, since)| now.saturating_duration_since(*since) < AI_RAISE_HELD_BACK);
        if self.held_back.iter().any(|(held, _)| *held == agent_id) {
            return AiRaise::FlashOnly;
        }
        if self
            .last_raise
            .is_some_and(|at| now.saturating_duration_since(at) < AI_RAISE_EVERY)
        {
            return AiRaise::FlashOnly;
        }
        self.last_raise = Some(now);
        if !self.raised_by.contains(&agent_id) {
            if self.raised_by.len() >= MOST_AI_RAISE_APPS {
                self.raised_by.remove(0);
            }
            self.raised_by.push(agent_id);
        }
        AiRaise::Show
    }

    /// The person closed or minimized the window: the apps that brought it up are held back.
    fn person_put_away(&mut self, now: Instant) {
        for agent_id in std::mem::take(&mut self.raised_by) {
            self.held_back.retain(|(held, _)| *held != agent_id);
            if self.held_back.len() >= MOST_AI_RAISE_APPS {
                self.held_back.remove(0);
            }
            self.held_back.push((agent_id, now));
        }
    }
}

#[derive(Clone)]
pub struct ResidentControl {
    quitting: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    force_refresh: Arc<AtomicBool>,
    close_handshake: Arc<Mutex<CloseHandshake>>,
    placement: Arc<Mutex<WindowPlacement>>,
    placement_dir: Option<std::path::PathBuf>,
    started_hidden: bool,
    #[cfg(feature = "agent_automation")]
    ai_raises: Arc<Mutex<AiRaiseGate>>,
    /// Whether the window is minimized, as its own events last said (read without asking it).
    #[cfg(feature = "agent_automation")]
    window_minimized: Arc<AtomicBool>,
}

impl Default for ResidentControl {
    fn default() -> Self {
        Self::new(false, None)
    }
}

impl ResidentControl {
    fn new(started_hidden: bool, placement_dir: Option<std::path::PathBuf>) -> Self {
        let initial_placement = placement_dir
            .as_deref()
            .map(WindowPlacement::load_from_dir)
            .unwrap_or_default();
        Self {
            quitting: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
            force_refresh: Arc::new(AtomicBool::new(false)),
            close_handshake: Arc::new(Mutex::new(CloseHandshake::default())),
            placement: Arc::new(Mutex::new(initial_placement)),
            placement_dir,
            started_hidden,
            #[cfg(feature = "agent_automation")]
            ai_raises: Arc::new(Mutex::new(AiRaiseGate::default())),
            #[cfg(feature = "agent_automation")]
            window_minimized: Arc::new(AtomicBool::new(false)),
        }
    }

    /// The person closed or minimized the window (see [`AiRaiseGate::person_put_away`]).
    #[cfg(feature = "agent_automation")]
    fn person_put_window_away(&self) {
        if let Ok(mut gate) = self.ai_raises.lock() {
            gate.person_put_away(Instant::now());
        }
    }

    fn remember_placement(&self, maximized: bool, minimized: bool, bounds: Option<WindowBounds>) {
        let updated = if let Ok(mut placement) = self.placement.lock() {
            *placement = placement.after_close(maximized, minimized, bounds);
            Some(*placement)
        } else {
            None
        };
        if let (Some(placement), Some(dir)) = (updated, self.placement_dir.as_deref()) {
            placement.save_to_dir(dir);
        }
    }

    fn track_live_placement(&self, maximized: bool, minimized: bool, bounds: Option<WindowBounds>) {
        if let Ok(mut placement) = self.placement.lock() {
            *placement = placement.after_close(maximized, minimized, bounds);
        }
    }

    fn placement(&self) -> WindowPlacement {
        self.placement
            .lock()
            .map(|placement| *placement)
            .unwrap_or_default()
    }

    pub fn started_hidden(&self) -> bool {
        self.started_hidden
    }

    pub fn request_refresh(&self) {
        self.force_refresh.store(true, Ordering::Release);
    }

    /// Called only after the frontend installed its close-request listener.
    /// Every later native close asks that live frontend; no asynchronous dirty
    /// flag can race the user's last keystroke and silently discard a draft.
    pub fn frontend_close_ready(&self) -> Result<Option<CloseRequest>, String> {
        Ok(self
            .close_handshake
            .lock()
            .map_err(|_| {
                "Code Hangar couldn't handle the close request. Try closing it again.".to_string()
            })?
            .mark_frontend_ready())
    }

    fn forget_frontend(&self) {
        if let Ok(mut handshake) = self.close_handshake.lock() {
            handshake.forget_frontend();
        }
    }

    fn begin_quit(&self) {
        self.quitting.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
    }

    pub(crate) fn is_quitting(&self) -> bool {
        self.quitting.load(Ordering::Acquire)
    }
}

pub fn setup(
    app: &mut App<Wry>,
    state: AppState,
    start_hidden: bool,
    placement_dir: std::path::PathBuf,
) -> tauri::Result<()> {
    let control = ResidentControl::new(start_hidden, Some(placement_dir));
    app.manage(control.clone());
    create_tray(app)?;
    start_refresh_loop(app.handle().clone(), state, control);

    if !start_hidden {
        show_main_window(app.handle());
        if app.get_webview_window("main").is_none() {
            crate::shell_open::show_startup_error(
                "Code Hangar couldn't open its window. If another copy just closed, wait a moment and open Code Hangar again.",
            );
        }
    }
    Ok(())
}

fn create_tray(app: &App<Wry>) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "resident-open", "Open Code Hangar", true, None::<&str>)?;
    let refresh = MenuItem::with_id(
        app,
        "resident-refresh",
        "Refresh projects now",
        true,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "resident-quit", "Exit Code Hangar", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &refresh, &separator, &quit])?;

    let mut builder = TrayIconBuilder::with_id("code-hangar-resident")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip("Code Hangar: keeping your project list up to date")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "resident-open" => show_main_window(app),
            "resident-refresh" => app.state::<ResidentControl>().request_refresh(),
            "resident-quit" => request_close(app, true),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            let should_open = matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            );
            if should_open {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    let _tray = builder.build(app)?;
    #[cfg(all(windows, feature = "agent_automation"))]
    notices::attach(app.handle(), &_tray);
    Ok(())
}

/// A Windows notice from Code Hangar's icon near the clock (owner rule, 6 Nov 2026: an AI app
/// started something while the window was hidden). Clicking it opens the window. Nothing
/// happens where Windows has no such notices or the icon isn't there.
#[cfg(feature = "agent_automation")]
pub(crate) fn show_notice(app: &AppHandle<Wry>, text: &str) {
    #[cfg(windows)]
    {
        let _ = app;
        notices::show(text);
    }
    #[cfg(not(windows))]
    {
        let _ = (app, text);
    }
}

/// The notice's own words: what started, then how to turn these off. At most what Windows
/// shows (255 UTF-16 units, as it counts them: an emoji takes two), so the last line always
/// survives; never more than the names the caller put in.
#[cfg(feature = "agent_automation")]
pub(crate) fn notice_body(text: &str) -> String {
    const HOW_TO_TURN_OFF: &str = "\nTo turn these off: Settings › AI assistance.";
    const MOST_UNITS: usize = 255;
    let room = MOST_UNITS - HOW_TO_TURN_OFF.encode_utf16().count();
    let mut body = String::new();
    if text.encode_utf16().count() <= room {
        body.push_str(text);
    } else {
        // Cut on a whole character, leaving one unit for "…".
        let mut used = 0;
        for c in text.chars() {
            if used + c.len_utf16() > room - 1 {
                break;
            }
            used += c.len_utf16();
            body.push(c);
        }
        body.push('…');
    }
    body.push_str(HOW_TO_TURN_OFF);
    body
}

#[cfg(all(windows, feature = "agent_automation"))]
mod notices {
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
    use std::sync::OnceLock;

    use tauri::{AppHandle, Wry};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Shell::{
        DefSubclassProc, SetWindowSubclass, Shell_NotifyIconW, NIF_INFO, NIIF_INFO,
        NIIF_RESPECT_QUIET_TIME, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    };

    /// The tray icon's own window, and the icon's number on it (found on the first notice).
    static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
    static TRAY_UID: AtomicU32 = AtomicU32::new(0);
    static APP: OnceLock<AppHandle<Wry>> = OnceLock::new();
    /// The message the tray icon's window gets for its icon's events (tray-icon 0.23's
    /// WM_USER_TRAYICON). A notice click arrives with it; were it ever different, a click
    /// just wouldn't open the window.
    const TRAY_CALLBACK_MESSAGE: u32 = 6002;
    const SUBCLASS_ID: usize = 0x4348_4e54;

    pub(super) fn attach(app: &AppHandle<Wry>, tray: &tauri::tray::TrayIcon<Wry>) {
        let _ = APP.set(app.clone());
        let Ok(hwnd) = tray.with_inner_tray_icon(|inner| inner.window_handle() as isize) else {
            return;
        };
        if hwnd == 0 {
            return;
        }
        TRAY_HWND.store(hwnd, Ordering::Release);
        // SAFETY: the window belongs to this thread (the app's main thread, where the tray
        // was just built) and lives as long as the tray icon; the procedure only forwards.
        unsafe {
            SetWindowSubclass(hwnd as HWND, Some(click_proc), SUBCLASS_ID, 0);
        }
    }

    unsafe extern "system" fn click_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if message == TRAY_CALLBACK_MESSAGE && (lparam as u32 & 0xffff) == NIN_BALLOONUSERCLICK {
            // The person clicked the notice: their own opening (shown and focused). Never done
            // inside this raw window procedure: handed to the app's own loop, and no panic may
            // unwind out of a Windows callback (it would end the process).
            let _ = std::panic::catch_unwind(open_after_click);
        }
        // SAFETY: forwarding the message unchanged to the next procedure.
        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
    }

    /// Queue the window's opening on the app's own loop, guarded there too.
    fn open_after_click() {
        let Some(app) = APP.get() else {
            return;
        };
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                super::show_main_window(&handle)
            }));
        });
    }

    fn copy_into(target: &mut [u16], text: &str) {
        let wide: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
        target[..wide.len()].copy_from_slice(&wide);
        target[wide.len()] = 0;
    }

    pub(super) fn show(text: &str) {
        let hwnd = TRAY_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return;
        }
        // SAFETY: a zeroed NOTIFYICONDATAW is valid (plain data); it names only this
        // process's own tray window and is read by Windows during the call.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd as HWND;
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
        copy_into(&mut data.szInfoTitle, "Code Hangar");
        copy_into(&mut data.szInfo, &super::notice_body(text));
        // The icon's number isn't exposed: the first that takes the notice is the one.
        let known = TRAY_UID.load(Ordering::Acquire);
        let candidates: Vec<u32> = if known != 0 {
            vec![known]
        } else {
            (1..=8).collect()
        };
        for uid in candidates {
            data.uID = uid;
            // SAFETY: `data` is a fully initialised NOTIFYICONDATAW of the right size.
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } != 0 {
                TRAY_UID.store(uid, Ordering::Release);
                return;
            }
        }
    }
}

/// The person's own opening of the window (the icon near the clock, a notice, Open with Code
/// Hangar, the first start): shown, restored and given the keyboard.
pub(crate) fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some((window, rebuilt_maximized)) = main_window_or_rebuild(app, true) {
        if rebuilt_maximized {
            // Maximised before it is shown, so it never flashes at its normal size.
            // Never call unminimize() right after maximize(): on Windows SW_RESTORE
            // un-maximises a maximised window.
            let _ = window.maximize();
        }
        let _ = window.show();
        if !rebuilt_maximized && window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        let _ = window.set_focus();
        let _ = app.emit("resident-window-shown", ());
    }
}

/// An AI app wants the window up (something to show the person, or a request waiting for
/// their answer). Never takes the keyboard: the window comes up behind what the person is
/// typing into, without being activated, and its taskbar button flashes. At most one such
/// raise every 30 s across all apps, none by an app the person just put away (2 minutes),
/// and a minimized window stays minimized: then only the taskbar button flashes and, while
/// the window isn't showing, a notice says what waits (owner review, 7 Nov 2026). Returns
/// whether the window came up.
#[cfg(feature = "agent_automation")]
pub(crate) fn raise_for_ai_app(
    app: &AppHandle<Wry>,
    agent_id: Option<i64>,
    what: hangar_api::ai_app_activity::WindowWanted,
) -> bool {
    let control = app.state::<ResidentControl>();
    if control.is_quitting() {
        return false;
    }
    // Kept by the window's own events: asking the window here would wait on the app's loop,
    // and the caller (an act) may hold a lock that loop is waiting for.
    let minimized = app.get_webview_window("main").is_some()
        && control.window_minimized.load(Ordering::Acquire);
    let decision = if minimized {
        AiRaise::FlashOnly
    } else {
        control
            .ai_raises
            .lock()
            .map(|mut gate| gate.decide(Instant::now(), agent_id))
            .unwrap_or(AiRaise::FlashOnly)
    };
    let shown = decision == AiRaise::Show && show_main_window_without_focus(app);
    if !shown {
        flash_main_window(app);
        if let (Some(agent_id), Some(state)) = (agent_id, app.try_state::<AppState>()) {
            hangar_api::ai_app_activity::notice_window_wanted(state.inner(), agent_id, what);
        }
    }
    shown
}

/// The window shown (made again if it was closed, at its normal size) without activating it.
#[cfg(feature = "agent_automation")]
fn show_main_window_without_focus(app: &AppHandle<Wry>) -> bool {
    if let Some(window) = app.get_webview_window("main") {
        return show_without_focus_now(app, window);
    }
    // Made again on a thread of its own: building a window waits on the app's loop, and the
    // caller (an act) may hold a lock that loop is waiting for.
    let app = app.clone();
    std::thread::Builder::new()
        .name("code-hangar-ai-window".to_string())
        .spawn(move || {
            if let Some((window, _)) = main_window_or_rebuild(&app, false) {
                show_without_focus_now(&app, window);
            }
        })
        .is_ok()
}

#[cfg(feature = "agent_automation")]
fn show_without_focus_now(app: &AppHandle<Wry>, window: tauri::WebviewWindow<Wry>) -> bool {
    let handle = app.clone();
    // On the app's own loop, so tao's own show comes after Windows' (see below).
    app.run_on_main_thread(move || {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            show_without_activating(&window);
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
            let _ = handle.emit("resident-window-shown", ());
        }));
    })
    .is_ok()
}

#[cfg(all(feature = "agent_automation", windows))]
fn show_without_activating(window: &tauri::WebviewWindow<Wry>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    };
    if let Ok(hwnd) = window.hwnd() {
        // SAFETY: this process's own top-level window, on the thread that owns it; only its
        // visibility and place among the windows change, never the keyboard.
        unsafe {
            SetWindowPos(
                hwnd.0 as _,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
    }
    // tao's own record of the window as shown (its later hide, focus and close rely on it).
    // The window is already visible, so Windows' SW_SHOW does nothing: no activation.
    let _ = window.show();
}

#[cfg(all(feature = "agent_automation", not(windows)))]
fn show_without_activating(window: &tauri::WebviewWindow<Wry>) {
    let _ = window.show();
}

/// Flash the window's taskbar button (when it has one: open, even minimized).
#[cfg(feature = "agent_automation")]
fn flash_main_window(app: &AppHandle<Wry>) {
    // Never waits on the app's loop (see `raise_for_ai_app`); a window without a taskbar
    // button just doesn't flash.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
    }
}

/// The main window, made again (hidden) if it was closed. `for_person`: the person opens it
/// (said: whether it was maximized when closed, for the caller to maximize it before showing
/// it); otherwise an AI app does, and it comes back at its normal size, never taking the keyboard.
fn main_window_or_rebuild<R: Runtime>(
    app: &AppHandle<R>,
    for_person: bool,
) -> Option<(tauri::WebviewWindow<R>, bool)> {
    let mut rebuilt_maximized = false;
    let window = app.get_webview_window("main").or_else(|| {
        let control = app.state::<ResidentControl>();
        control.forget_frontend();
        // Right after another build exits, WebView2's helper process can briefly hold
        // the user-data-folder lock. Retry a few times before giving up so normal
        // relaunches never strand the app hidden in the tray.
        const BUILD_ATTEMPTS: usize = 6;
        let mut built = None;
        for attempt in 0..BUILD_ATTEMPTS {
            if let Some(existing) = app.get_webview_window("main") {
                built = Some(existing);
                break;
            }
            match WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("Code Hangar")
                .inner_size(1280.0, 820.0)
                .min_inner_size(960.0, 640.0)
                .visible(false)
                // Made again for an AI app: it never takes the keyboard when it first shows.
                .focused(for_person)
                .build()
            {
                Ok(window) => {
                    built = Some(window);
                    break;
                }
                Err(_error) if attempt + 1 < BUILD_ATTEMPTS => {
                    if let Some(existing) = app.get_webview_window("main") {
                        built = Some(existing);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                Err(_error) => {
                    eprintln!(
                        "Code Hangar couldn't create its window; raw OS details were not logged."
                    );
                }
            }
        }
        built.inspect(|window| {
            // Made again from the tray or on a fresh start: where it was when it was
            // closed, and maximised again when it was.
            let placement = control.placement();
            if let Some(bounds) = placement.bounds.filter(WindowBounds::sane) {
                let monitors: Vec<(i32, i32, u32, u32)> = window
                    .available_monitors()
                    .unwrap_or_default()
                    .iter()
                    .map(|monitor| {
                        let area = monitor.work_area();
                        (
                            area.position.x,
                            area.position.y,
                            area.size.width,
                            area.size.height,
                        )
                    })
                    .collect();
                if bounds.reachable_on(&monitors) {
                    let _ = window.set_size(tauri::PhysicalSize::new(bounds.width, bounds.height));
                    let _ = window.set_position(tauri::PhysicalPosition::new(bounds.x, bounds.y));
                }
            }
            rebuilt_maximized = placement.maximized && for_person;
        })
    });
    if let Some(window) = &window {
        record_question_owner(window);
    }
    window.map(|window| (window, rebuilt_maximized))
}

/// Make the main window the owner of every Windows question
/// (`hangar_api::native_question`): they open in front of it, on its monitor.
pub(crate) fn record_question_owner<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        hangar_core::set_native_question_owner(hwnd.0 as isize);
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Whether the person sees the window: open, visible and not minimized.
#[cfg(feature = "agent_automation")]
pub(crate) fn window_showing<R: Runtime>(window: &tauri::WebviewWindow<R>) -> bool {
    window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
}

pub fn handle_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    // Every Windows question belongs to this window while it exists (opens in front of it,
    // on its monitor); none once it is destroyed.
    #[cfg(windows)]
    if matches!(event, WindowEvent::Destroyed) {
        hangar_core::set_native_question_owner(0);
    } else if let Ok(hwnd) = window.hwnd() {
        hangar_core::set_native_question_owner(hwnd.0 as isize);
    }
    // AI apps' notices are for when the person doesn't see the window: said at once as it
    // is minimized, restored or closed to the clock (the AI worker also looks every second).
    #[cfg(feature = "agent_automation")]
    match event {
        WindowEvent::Destroyed => {
            hangar_api::ai_app_activity::set_window_showing(false);
            window
                .app_handle()
                .state::<ResidentControl>()
                .window_minimized
                .store(false, Ordering::Release);
        }
        WindowEvent::Focused(_) | WindowEvent::Resized(_) => {
            let minimized = window.is_minimized().unwrap_or(true);
            hangar_api::ai_app_activity::set_window_showing(
                window.is_visible().unwrap_or(false) && !minimized,
            );
            let control = window.app_handle().state::<ResidentControl>();
            control.window_minimized.store(minimized, Ordering::Release);
            // Only the person minimizes the window (an AI app's raise never does): the apps
            // that brought it up are held back for a while.
            if minimized && matches!(event, WindowEvent::Resized(_)) {
                control.person_put_window_away();
            }
        }
        _ => {}
    }
    if matches!(event, WindowEvent::Resized(_) | WindowEvent::Moved(_))
        && window.is_visible().unwrap_or(false)
    {
        let bounds = match (window.outer_position(), window.inner_size()) {
            (Ok(position), Ok(size)) => Some(WindowBounds {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }),
            _ => None,
        };
        window
            .app_handle()
            .state::<ResidentControl>()
            .track_live_placement(
                window.is_maximized().unwrap_or(false),
                window.is_minimized().unwrap_or(false),
                bounds,
            );
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        let control = window.app_handle().state::<ResidentControl>();
        if !control.is_quitting() {
            api.prevent_close();
            request_close(window.app_handle(), false);
        }
    } else if matches!(event, WindowEvent::Destroyed) {
        window
            .app_handle()
            .state::<ResidentControl>()
            .forget_frontend();
    }
}

fn request_close<R: Runtime>(app: &AppHandle<R>, quit: bool) {
    let control = app.state::<ResidentControl>();
    let Some(window) = app.get_webview_window("main") else {
        if quit {
            control.begin_quit();
            app.exit(0);
        }
        return;
    };
    let decision = match control.close_handshake.lock() {
        Ok(mut handshake) => handshake.request(quit),
        // Retain the window if coordination failed; never infer permission.
        Err(_) => return,
    };
    match decision {
        CloseDecision::CloseNow => {
            let _ = finish_close(app, quit);
        }
        CloseDecision::Waiting => {}
        CloseDecision::Ask(request) => {
            if quit {
                let _ = window.show();
                if window.is_minimized().unwrap_or(false) {
                    let _ = window.unminimize();
                }
                let _ = window.set_focus();
            }
            if window
                .emit("resident-close-requested", request.event())
                .is_err()
            {
                if let Ok(mut handshake) = control.close_handshake.lock() {
                    let _ = handshake.respond(request.request_id, false);
                }
                // An absent/broken listener must never cause data loss. Keep
                // the frontend ready so the next attempt can retry the request.
            }
        }
    }
}

pub fn respond_to_close<R: Runtime>(
    app: &AppHandle<R>,
    request_id: u64,
    allow: bool,
) -> Result<(), String> {
    let control = app.state::<ResidentControl>();
    let decision = control
        .close_handshake
        .lock()
        .map_err(|_| {
            "Code Hangar couldn't handle the close request. Try closing it again.".to_string()
        })?
        .respond(request_id, allow)?;
    if let Some(quit) = decision {
        finish_close(app, quit)?;
    }
    Ok(())
}

fn finish_close<R: Runtime>(app: &AppHandle<R>, quit: bool) -> Result<(), String> {
    // A private-file permission given to an AI app lasts "until you close Code Hangar's
    // window": closing it (even when Code Hangar keeps running near the clock) ends them.
    #[cfg(feature = "agent_automation")]
    if let Some(state) = app.try_state::<AppState>() {
        let _ = hangar_api::ai_client_surface::clear_private_grants(state.inner());
        // Closed to the clock, AI apps' acts keep working (owner rule, 6 Nov 2026); quitting
        // refuses them from now on and ends the "still running" signal at once.
        let _ = hangar_api::ai_client_surface::desktop_heartbeat_window_closed(state.inner(), quit);
    }
    // The person closed the window: the AI apps that brought it up can't bring it straight back.
    #[cfg(feature = "agent_automation")]
    app.state::<ResidentControl>().person_put_window_away();
    if let Some(window) = app.get_webview_window("main") {
        let bounds = match (window.outer_position(), window.inner_size()) {
            (Ok(position), Ok(size)) => Some(WindowBounds {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }),
            _ => None,
        };
        app.state::<ResidentControl>().remember_placement(
            window.is_maximized().unwrap_or(false),
            window.is_minimized().unwrap_or(false),
            bounds,
        );
    }
    if quit {
        app.state::<ResidentControl>().begin_quit();
        app.exit(0);
    } else if let Some(window) = app.get_webview_window("main") {
        // The frontend has either not initialized yet or has explicitly agreed
        // to dispose its buffers. Keep only the resident service after close:
        // the window is destroyed, not hidden, so no page keeps running (and
        // polling) near the clock and nothing the person agreed to discard
        // comes back. Where it was is remembered, so the tray opens it there.
        window.destroy().map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn start_refresh_loop(app: AppHandle<Wry>, state: AppState, control: ResidentControl) {
    std::thread::spawn(move || {
        // The encrypted DB opens on its own worker. The resident service waits for
        // that gate instead of competing with startup or surfacing transient errors.
        loop {
            if control.stop.load(Ordering::Acquire) {
                return;
            }
            match state.startup_status().state.as_str() {
                "ready" => break,
                "failed" => return,
                _ => std::thread::sleep(Duration::from_millis(250)),
            }
        }

        let mut first_pass = true;
        let mut last_quick = Instant::now()
            .checked_sub(QUICK_REFRESH_INTERVAL)
            .unwrap_or_else(Instant::now);
        let mut last_complete = Instant::now();
        loop {
            if control.stop.load(Ordering::Acquire) {
                return;
            }
            let forced = control.force_refresh.swap(false, Ordering::AcqRel);
            let quick_due = last_quick.elapsed() >= QUICK_REFRESH_INTERVAL;
            if first_pass || forced || quick_due {
                // Startup and 30-second ticks perform only bounded fingerprint
                // probes. They never promote a changing live project to a full
                // root scan; only the six-hour reconciliation or an explicit tray
                // refresh may start the one-worker background inventory.
                let complete_due = forced || last_complete.elapsed() >= COMPLETE_REFRESH_INTERVAL;
                match hangar_api::background_refresh_resident(&state, complete_due) {
                    Ok(Some(job_id)) => {
                        // No paths or file contents travel on the event bus; the UI
                        // receives only the opaque local job id for progress polling.
                        let _ = app.emit("background-scan-started", job_id);
                    }
                    Ok(None) => {}
                    Err(_) => {
                        // A foreground scan may win the race after candidate
                        // selection. The next bounded pass retries naturally.
                    }
                }
                first_pass = false;
                last_quick = Instant::now();
                if complete_due {
                    last_complete = Instant::now();
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A notice says what started and how to turn these off, within what Windows shows; a
    /// flood of text an app could slip into a name is cut, never spilled.
    #[test]
    #[cfg(feature = "agent_automation")]
    fn a_notice_fits_and_says_how_to_turn_it_off() {
        let body = notice_body("AI app «Claude»: asked to back up my-app");
        assert_eq!(
            body,
            "AI app «Claude»: asked to back up my-app\nTo turn these off: Settings › AI assistance."
        );
        let long = notice_body(&"x".repeat(1_000));
        assert!(long.encode_utf16().count() <= 255);
        assert!(long.contains('…'));
        assert!(long.ends_with("Settings › AI assistance."));
        // Windows counts UTF-16 units: a name of emoji (two units each) still leaves the
        // last line whole, and no emoji is cut in half.
        for text in [
            "🙂".repeat(300),
            format!("a{}", "🙂".repeat(300)),
            "é".repeat(300),
        ] {
            let body = notice_body(&text);
            assert!(
                body.encode_utf16().count() <= 255,
                "{}",
                body.encode_utf16().count()
            );
            assert!(body.ends_with("\nTo turn these off: Settings › AI assistance."));
            assert!(body.contains('…'));
        }
        // Exactly at the limit: nothing is cut.
        let room = 255
            - "\nTo turn these off: Settings › AI assistance."
                .encode_utf16()
                .count();
        let fits = "x".repeat(room);
        assert_eq!(
            notice_body(&fits),
            format!("{fits}\nTo turn these off: Settings › AI assistance.")
        );
        assert!(notice_body(&format!("{fits}x")).contains('…'));
    }

    /// Review 7 Nov 2026 (M1): AI apps together bring the window up at most once every 30 s;
    /// after the person closes or minimizes it, an app that brought it up only flashes for 2
    /// minutes (others aren't held back by that app); an unnamed app never brings it up.
    #[test]
    #[cfg(feature = "agent_automation")]
    fn ai_apps_bring_the_window_up_rarely_and_never_straight_back() {
        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let mut gate = AiRaiseGate::default();
        assert_eq!(gate.decide(at(0), Some(1)), AiRaise::Show);
        // Two apps alternating (requests and shows) every 5 s: only flashes for 30 s.
        for second in (5..30).step_by(5) {
            let app = if second % 10 == 0 { 1 } else { 2 };
            assert_eq!(gate.decide(at(second), Some(app)), AiRaise::FlashOnly);
        }
        assert_eq!(gate.decide(at(30), Some(2)), AiRaise::Show);
        // In 10 minutes of trying every second, at most 20 raises.
        let mut gate = AiRaiseGate::default();
        let shown = (0..600u64)
            .filter(|second| gate.decide(at(*second), Some((*second % 3) as i64)) == AiRaise::Show)
            .count();
        assert!(shown <= 20, "{shown}");
        // The person closes the window an app brought up: that app only flashes for 2 min.
        let mut gate = AiRaiseGate::default();
        assert_eq!(gate.decide(at(0), Some(1)), AiRaise::Show);
        gate.person_put_away(at(10));
        assert_eq!(gate.decide(at(40), Some(1)), AiRaise::FlashOnly);
        assert_eq!(gate.decide(at(129), Some(1)), AiRaise::FlashOnly);
        // Another app may (once the 30 s are up), and is then held back in its turn.
        assert_eq!(gate.decide(at(41), Some(2)), AiRaise::Show);
        gate.person_put_away(at(50));
        assert_eq!(gate.decide(at(131), Some(1)), AiRaise::Show);
        assert_eq!(gate.decide(at(169), Some(2)), AiRaise::FlashOnly);
        // A flash-only answer never starts the 30 s again.
        assert_eq!(gate.decide(at(171), Some(2)), AiRaise::Show);
        // An app not named never brings the window up.
        assert_eq!(
            AiRaiseGate::default().decide(at(0), None),
            AiRaise::FlashOnly
        );
        // Many apps can't grow the memory without end.
        let mut gate = AiRaiseGate::default();
        for app in 0..1_000 {
            let _ = gate.decide(at(app as u64 * 31), Some(app));
            gate.person_put_away(at(app as u64 * 31));
        }
        assert!(gate.raised_by.len() <= MOST_AI_RAISE_APPS);
        assert!(gate.held_back.len() <= MOST_AI_RAISE_APPS);
    }

    /// Review 7 Nov 2026 (M1, M2): AI apps' raises never take the keyboard (no focus call
    /// on their path, and no activation in Windows), the person's own opening still does, and
    /// a notice click is handed to the app's loop behind a panic guard.
    #[test]
    #[cfg(feature = "agent_automation")]
    fn ai_raises_never_take_the_keyboard_and_clicks_leave_the_window_procedure() {
        let source = include_str!("resident.rs");
        let body = |start: &str, end: &str| {
            source
                .split(start)
                .nth(1)
                .and_then(|rest| rest.split(end).next())
                .unwrap()
                .to_string()
        };
        let ai = body("pub(crate) fn raise_for_ai_app(", "\n/// Flash the window");
        assert!(!ai.contains("set_focus"), "{ai}");
        assert!(!ai.contains("unminimize"), "{ai}");
        assert!(!ai.contains("show_main_window("), "{ai}");
        assert!(ai.contains("SWP_NOACTIVATE"), "{ai}");
        // Nothing on the caller's thread waits on the app's loop (an act may hold a lock it
        // waits for): no window getters, and a window is made again on a thread of its own.
        let caller = body(
            "pub(crate) fn raise_for_ai_app(",
            "\n#[cfg(feature = \"agent_automation\")]\nfn show_without_focus_now(",
        );
        for getter in ["is_minimized()", "is_visible()", "is_focused()", "hwnd()"] {
            assert!(!caller.contains(getter), "{getter}: {caller}");
        }
        assert!(caller.contains("std::thread::Builder::new()"), "{caller}");
        let flash = body("fn flash_main_window(", "\n}\n");
        assert!(!flash.contains("is_visible()"), "{flash}");
        assert!(ai.contains(".focused(for_person)") || source.contains(".focused(for_person)"));
        let person = body("pub(crate) fn show_main_window<", "\n}\n");
        assert!(person.contains("set_focus()"), "{person}");
        assert!(
            person.contains("main_window_or_rebuild(app, true)"),
            "{person}"
        );
        let click = body(
            "unsafe extern \"system\" fn click_proc(",
            "\n    fn copy_into(",
        );
        assert!(click.contains("catch_unwind(open_after_click)"), "{click}");
        assert!(click.contains("run_on_main_thread"), "{click}");
        assert!(click.contains("AssertUnwindSafe"), "{click}");
        let direct = body(
            "unsafe extern \"system\" fn click_proc(",
            "\n    /// Queue the",
        );
        assert!(!direct.contains("show_main_window"), "{direct}");
        // The desktop's AI paths go through the limits, never the person's opening.
        let main = include_str!("main.rs");
        let shows = main
            .split("fn push_ai_app_show(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(shows.contains("resident::raise_for_ai_app("), "{shows}");
        assert!(!shows.contains("show_main_window"), "{shows}");
        let actions = main
            .split("fn run_ai_desktop_action(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(!actions.contains("show_main_window"), "{actions}");
        let worker = main
            .split("fn start_ai_request_worker(")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(!worker.contains("show_main_window"), "{worker}");
        assert!(worker.contains("WindowWanted::Answer"), "{worker}");
    }

    #[test]
    fn resident_control_coalesces_manual_refresh_requests() {
        let control = ResidentControl::default();
        control.request_refresh();
        control.request_refresh();
        assert!(control.force_refresh.swap(false, Ordering::AcqRel));
        assert!(!control.force_refresh.swap(false, Ordering::AcqRel));
    }

    /// The window's close guard reads `nativeQuestionOpen`: with a Windows
    /// question open it asks nothing in the app (that question would sit
    /// under the Windows one). The fact is read when the event is sent.
    #[test]
    fn a_close_request_says_whether_a_windows_question_is_open() {
        let request = CloseRequest {
            request_id: 7,
            quit: true,
        };
        assert_eq!(
            serde_json::to_value(request.event_with(true)).unwrap(),
            serde_json::json!({ "requestId": 7, "quit": true, "nativeQuestionOpen": true })
        );
        assert_eq!(
            serde_json::to_value(request.event_with(false)).unwrap()["nativeQuestionOpen"],
            serde_json::json!(false)
        );
        // `event` reads the one shared slot, in every edition.
        let slot = hangar_core::NativeQuestionSlot::acquire();
        if let Ok(slot) = slot {
            assert!(request.event().native_question_open);
            drop(slot);
        }
    }

    /// Live walk of 2026-10-20: reopening from the tray rebuilt the window at
    /// 1280×820 and lost its maximised state.
    #[test]
    fn a_window_closed_to_the_tray_is_remembered_where_it_was() {
        let normal = WindowBounds {
            x: 120,
            y: 80,
            width: 1500,
            height: 900,
        };
        let screen = WindowBounds {
            x: -8,
            y: -8,
            width: 2576,
            height: 1400,
        };
        let control = ResidentControl::default();
        assert_eq!(control.placement(), WindowPlacement::default());
        control.remember_placement(false, false, Some(normal));
        assert_eq!(
            control.placement(),
            WindowPlacement {
                maximized: false,
                bounds: Some(normal)
            }
        );
        // Maximised: remembered as maximised, keeping the normal bounds.
        control.remember_placement(true, false, Some(screen));
        assert_eq!(
            control.placement(),
            WindowPlacement {
                maximized: true,
                bounds: Some(normal)
            }
        );
        // Minimised (Windows reports -32000): nothing changes.
        control.remember_placement(
            false,
            true,
            Some(WindowBounds {
                x: -32000,
                y: -32000,
                width: 160,
                height: 28,
            }),
        );
        assert!(control.placement().maximized);
        assert_eq!(control.placement().bounds, Some(normal));
        // A zero size is never remembered.
        control.remember_placement(
            false,
            false,
            Some(WindowBounds {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            }),
        );
        assert_eq!(control.placement().bounds, Some(normal));
        assert!(!control.placement().maximized);
    }

    #[test]
    fn a_remembered_position_on_an_unplugged_monitor_is_not_used() {
        let primary = (0, 0, 1920, 1040);
        let right = (1920, 0, 2560, 1400);
        let on_right = WindowBounds {
            x: 2100,
            y: 100,
            width: 1200,
            height: 800,
        };
        assert!(on_right.reachable_on(&[primary, right]));
        assert!(!on_right.reachable_on(&[primary]));
        let title_bar_above = WindowBounds {
            x: 100,
            y: -400,
            width: 1200,
            height: 800,
        };
        assert!(!title_bar_above.reachable_on(&[primary]));
        assert!(!on_right.reachable_on(&[]));
    }

    #[test]
    fn resident_control_remembers_how_the_process_started() {
        assert!(ResidentControl::new(true, None).started_hidden());
        assert!(!ResidentControl::default().started_hidden());
    }

    #[test]
    fn close_before_frontend_initialization_needs_no_draft_question() {
        let mut handshake = CloseHandshake::default();
        assert!(matches!(handshake.request(false), CloseDecision::CloseNow));
        assert!(matches!(handshake.request(true), CloseDecision::CloseNow));
    }

    #[test]
    fn ready_frontend_must_respond_and_duplicate_close_cannot_upgrade_to_quit() {
        let mut handshake = CloseHandshake {
            frontend_ready: true,
            ..CloseHandshake::default()
        };
        let CloseDecision::Ask(request) = handshake.request(false) else {
            panic!("Expected frontend close request");
        };
        assert!(matches!(handshake.request(true), CloseDecision::Waiting));
        assert_eq!(
            handshake.respond(request.request_id, true).unwrap(),
            Some(false)
        );
        assert!(handshake.respond(request.request_id, true).is_err());
    }

    #[test]
    fn cancelled_close_and_stale_acknowledgements_leave_new_request_pending() {
        let mut handshake = CloseHandshake {
            frontend_ready: true,
            ..CloseHandshake::default()
        };
        let CloseDecision::Ask(first) = handshake.request(true) else {
            panic!("Expected frontend exit request");
        };
        assert_eq!(handshake.respond(first.request_id, false).unwrap(), None);
        let CloseDecision::Ask(second) = handshake.request(true) else {
            panic!("Expected a new frontend exit request");
        };
        assert_ne!(first.request_id, second.request_id);
        assert!(handshake.respond(first.request_id, true).is_err());
        assert_eq!(handshake.pending, Some(second));
        assert_eq!(
            handshake.respond(second.request_id, true).unwrap(),
            Some(true)
        );
    }

    #[test]
    fn recreated_webview_cannot_accept_previous_window_response() {
        let mut handshake = CloseHandshake {
            frontend_ready: true,
            ..CloseHandshake::default()
        };
        let CloseDecision::Ask(request) = handshake.request(false) else {
            panic!("Expected frontend close request");
        };
        handshake.forget_frontend();
        assert!(handshake.respond(request.request_id, true).is_err());
        assert!(matches!(handshake.request(false), CloseDecision::CloseNow));
    }

    #[test]
    fn listener_reinstallation_replays_pending_close_without_changing_its_intent() {
        for quit in [false, true] {
            let mut handshake = CloseHandshake::default();
            assert_eq!(handshake.mark_frontend_ready(), None);
            let CloseDecision::Ask(request) = handshake.request(quit) else {
                panic!("Expected frontend close request");
            };

            assert_eq!(handshake.mark_frontend_ready(), Some(request));
            assert_eq!(handshake.mark_frontend_ready(), Some(request));
            assert_eq!(handshake.pending, Some(request));
            assert!(matches!(handshake.request(!quit), CloseDecision::Waiting));
            assert_eq!(handshake.respond(request.request_id, false).unwrap(), None);
            assert_eq!(handshake.mark_frontend_ready(), None);
        }
    }

    #[test]
    fn ready_after_window_destruction_does_not_replay_a_stale_request() {
        let mut handshake = CloseHandshake::default();
        assert_eq!(handshake.mark_frontend_ready(), None);
        let CloseDecision::Ask(first) = handshake.request(true) else {
            panic!("Expected frontend exit request");
        };
        handshake.forget_frontend();
        assert_eq!(handshake.mark_frontend_ready(), None);
        let CloseDecision::Ask(second) = handshake.request(false) else {
            panic!("Expected new frontend close request");
        };
        assert!(second.request_id > first.request_id);
        assert!(handshake.respond(first.request_id, true).is_err());
        assert_eq!(handshake.pending, Some(second));
    }

    #[test]
    fn window_placement_persists_maximized_and_bounds_and_ignores_corrupt_files() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            WindowPlacement::load_from_dir(dir.path()),
            WindowPlacement::default()
        );

        let saved = WindowPlacement {
            maximized: true,
            bounds: Some(WindowBounds {
                x: 120,
                y: 80,
                width: 1400,
                height: 900,
            }),
        };
        saved.save_to_dir(dir.path());
        assert_eq!(WindowPlacement::load_from_dir(dir.path()), saved);

        // Corrupt JSON falls back cleanly without crashing startup.
        std::fs::write(dir.path().join(WINDOW_PLACEMENT_FILE), b"{not-json").unwrap();
        assert_eq!(
            WindowPlacement::load_from_dir(dir.path()),
            WindowPlacement::default()
        );

        // Oversized files are ignored without reading them.
        std::fs::write(
            dir.path().join(WINDOW_PLACEMENT_FILE),
            vec![b' '; (MAX_WINDOW_PLACEMENT_BYTES + 64) as usize],
        )
        .unwrap();
        assert_eq!(
            WindowPlacement::load_from_dir(dir.path()),
            WindowPlacement::default()
        );
    }

    #[test]
    fn show_main_window_guards_unminimize_so_maximized_windows_stay_maximized() {
        let source = include_str!("resident.rs");
        let person = source
            .split("pub(crate) fn show_main_window<")
            .nth(1)
            .and_then(|rest| rest.split("\n}\n").next())
            .unwrap();
        assert!(person.contains("window.maximize()"), "{person}");
        assert!(
            person.contains("!rebuilt_maximized && window.is_minimized()"),
            "unminimize must be guarded so Windows SW_RESTORE does not un-maximize: {person}"
        );
    }
}
