use serde::{Deserialize, Serialize};

pub mod question_text;
pub mod secret_masking;
pub use secret_masking::redact_secrets;

/// One process-wide slot for the native Windows question. Every part of the program that can put a
/// question on screen takes this slot first, so two questions can never be stacked — two dialogs at
/// once are confusing and easy to answer wrongly. It lives here, in the crate both the desktop
/// shell and the API layer already depend on, so the slot is genuinely one slot rather than one per
/// module. Held for as long as the dialog is up, and released on drop, including on an early return.
pub struct NativeQuestionSlot(());

/// Another native question is already on screen. The caller turns this into its own refusal words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeQuestionBusy;

impl NativeQuestionSlot {
    /// Take the slot, or refuse when another native question is already open.
    pub fn acquire() -> Result<Self, NativeQuestionBusy> {
        if NATIVE_QUESTION_OPEN
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .is_err()
        {
            return Err(NativeQuestionBusy);
        }
        Ok(Self(()))
    }

    /// Whether a native question holds the slot right now. A read only: unlike
    /// probing with [`Self::acquire`], it never takes the slot, so it can't make
    /// a question that is about to open refuse itself.
    pub fn is_open() -> bool {
        NATIVE_QUESTION_OPEN.load(std::sync::atomic::Ordering::Acquire)
    }
}

impl Drop for NativeQuestionSlot {
    fn drop(&mut self) {
        NATIVE_QUESTION_OPEN.store(false, std::sync::atomic::Ordering::Release);
    }
}

static NATIVE_QUESTION_OPEN: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The main window every Windows question belongs to, as a raw window handle (0: no window,
/// for example before it exists or after it was closed to the icon near the clock). The
/// desktop sets it whenever the main window is made, shown or moved, and clears it when the
/// window is destroyed; the code that opens a Windows question reads it and checks it is still
/// a live window of this process before using it. It lives here so the desktop shell and the
/// API layer read the same one.
static NATIVE_QUESTION_OWNER: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);

/// Record the main window's handle (0 when there is none).
pub fn set_native_question_owner(window_handle: isize) {
    NATIVE_QUESTION_OWNER.store(window_handle, std::sync::atomic::Ordering::Release);
}

/// The main window's handle as last recorded, or 0.
pub fn native_question_owner() -> isize {
    NATIVE_QUESTION_OWNER.load(std::sync::atomic::Ordering::Acquire)
}

/// The refusal every Windows question gives inside a test run.
pub const NATIVE_QUESTION_IN_TEST: &str =
    "A test reached a real Windows question. Tests must stop before it; nothing was asked and nothing was changed.";

/// Whether this process must never open a real Windows question or window: a test run. A
/// test that reaches one would block `cargo test` on a window on the desktop. True inside
/// this crate's own tests and, in debug
/// builds only, for any executable shaped like Cargo's hashed test binaries (`deps\name-<16
/// hex>.exe`), which covers every crate's unit and integration tests. Release builds compile
/// the executable check out, so renaming a shipped executable can never silence a question.
pub fn native_questions_forbidden() -> bool {
    if cfg!(test) {
        return true;
    }
    #[cfg(debug_assertions)]
    {
        static TEST_BINARY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *TEST_BINARY
            .get_or_init(|| std::env::current_exe().is_ok_and(|exe| is_cargo_test_executable(&exe)))
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

/// Cargo's hashed test executable shape: a file in a `deps` folder named `<name>-<16 hex>`.
pub fn is_cargo_test_executable(exe: &std::path::Path) -> bool {
    let in_deps = exe
        .parent()
        .and_then(std::path::Path::file_name)
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("deps"));
    let hashed = exe
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.rsplit_once('-'))
        .is_some_and(|(name, hash)| {
            !name.is_empty() && hash.len() == 16 && hash.chars().all(|c| c.is_ascii_hexdigit())
        });
    in_deps && hashed
}

thread_local! {
    static AI_CAUSED_QUESTIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static AI_CAUSING_APP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// While held, every Yes/No question this thread shows was caused by an AI app, which
/// chose when it appears: it may pop up while the person is typing, and a typed "y"
/// answers Yes. Such questions go through [`guarded_yes`]. Released on drop.
pub struct AiCausedQuestions {
    was: bool,
    app_was: Option<Option<String>>,
}

impl AiCausedQuestions {
    pub fn begin() -> Self {
        let was = AI_CAUSED_QUESTIONS.with(|flag| flag.replace(true));
        Self { was, app_was: None }
    }

    /// The same, naming the AI app that caused the questions ([`ai_causing_app`]), so a
    /// question can say "<app> asked".
    pub fn begin_for_app(app: &str) -> Self {
        let was = AI_CAUSED_QUESTIONS.with(|flag| flag.replace(true));
        let app_was = AI_CAUSING_APP.with(|name| name.replace(Some(app.to_string())));
        Self {
            was,
            app_was: Some(app_was),
        }
    }
}

impl Drop for AiCausedQuestions {
    fn drop(&mut self) {
        let was = self.was;
        AI_CAUSED_QUESTIONS.with(|flag| flag.set(was));
        if let Some(app_was) = self.app_was.take() {
            AI_CAUSING_APP.with(|name| *name.borrow_mut() = app_was);
        }
    }
}

/// Whether a question shown on this thread now was caused by an AI app.
pub fn ai_caused_questions() -> bool {
    AI_CAUSED_QUESTIONS.with(std::cell::Cell::get)
}

/// Whether what this thread says goes to an AI app (the mark [`AiCausedQuestions`] keeps):
/// then a refusal names no folder and no project, since the app may not have been given it.
/// The mark is per thread: work that moves to another thread begins it again there.
pub fn answering_ai_app() -> bool {
    ai_caused_questions()
}

/// The name of the AI app that caused the questions this thread shows now, when known
/// (raw: a question shows it through its own safe-text filter).
pub fn ai_causing_app() -> Option<String> {
    if !ai_caused_questions() {
        return None;
    }
    AI_CAUSING_APP.with(|name| name.borrow().clone())
}

/// A Yes faster than this, to a question an AI app caused, is asked again.
pub const QUICK_YES: std::time::Duration = std::time::Duration::from_millis(1500);

/// The words added when a question is asked again after a quick Yes.
pub const QUICK_YES_AGAIN: &str = "You answered very quickly. To be sure a key press didn't answer for you: Yes goes ahead. No changes nothing.";

/// Show a Yes/No question through `show(asked_again)`. Outside [`AiCausedQuestions`] it is
/// shown once. Inside, a Yes counts only when it comes at least [`QUICK_YES`] after the
/// question appeared; a quicker Yes is asked again, and three quick Yeses count as No.
pub fn guarded_yes(mut show: impl FnMut(bool) -> Result<bool, String>) -> Result<bool, String> {
    if !AI_CAUSED_QUESTIONS.with(std::cell::Cell::get) {
        return show(false);
    }
    for attempt in 0..3 {
        let shown = std::time::Instant::now();
        if !show(attempt > 0)? {
            return Ok(false);
        }
        if shown.elapsed() >= QUICK_YES {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod guarded_yes_tests {
    use super::*;

    #[test]
    fn the_app_that_caused_a_question_is_known_only_while_it_holds_the_guard() {
        assert_eq!(ai_causing_app(), None);
        {
            let _outer = AiCausedQuestions::begin();
            // AI-caused, app unknown.
            assert_eq!(ai_causing_app(), None);
            {
                let _named = AiCausedQuestions::begin_for_app("Cursor");
                assert!(ai_caused_questions());
                assert_eq!(ai_causing_app().as_deref(), Some("Cursor"));
            }
            // Back to the outer guard: still AI-caused, the name is gone.
            assert!(ai_caused_questions());
            assert_eq!(ai_causing_app(), None);
        }
        assert!(!ai_caused_questions());
        assert_eq!(ai_causing_app(), None);
    }

    #[test]
    fn only_questions_an_ai_caused_are_guarded_and_quick_yeses_never_pass() {
        // Not AI-caused: one question, its answer as given.
        let mut shown = 0;
        assert!(guarded_yes(|_| {
            shown += 1;
            Ok(true)
        })
        .unwrap());
        assert_eq!(shown, 1);

        let _ai = AiCausedQuestions::begin();
        // Quick Yes three times: No, and the second and third say why they are back.
        let mut again = Vec::new();
        assert!(!guarded_yes(|asked_again| {
            again.push(asked_again);
            Ok(true)
        })
        .unwrap());
        assert_eq!(again, vec![false, true, true]);
        // A No is a No at once.
        let mut shown = 0;
        assert!(!guarded_yes(|_| {
            shown += 1;
            Ok(false)
        })
        .unwrap());
        assert_eq!(shown, 1);
        // A considered Yes passes.
        assert!(guarded_yes(|_| {
            std::thread::sleep(QUICK_YES);
            Ok(true)
        })
        .unwrap());
    }
}

/// One AI tool the Deep Scan can look for, plus whether it appears to be installed
/// on this machine (its config/home directory exists). Lets the UI show only the
/// tools actually present instead of a fixed list. WSL tools are handled
/// separately (opt-in), so this probe is Windows/host-side only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InstalledApp {
    pub id: String,
    pub label: String,
    pub present: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartupStatus {
    pub state: String,
    pub message: String,
    pub elapsed_ms: u64,
    pub db_open_ms: Option<u64>,
    /// Something the person should hear about once the app is ready, such as
    /// the result of a "Start over" applied at this launch. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<StartupNotice>,
}

/// A one-time message about what happened while the app was starting.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StartupNotice {
    /// Stable code the interface can act on, e.g. `start_over_recovery_kept`.
    pub code: String,
    /// `info` or `attention`.
    pub tone: String,
    pub title: String,
    pub detail: String,
    /// Raw error text for "Technical details", when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub technical: Option<String>,
}

/// Read-only inspection of a file or folder supplied by the operating-system
/// shell. Unknown paths are inspected before any root is registered or scanned
/// so the UI can ask how the user wants to open them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenTargetInspection {
    pub input_path: String,
    pub target_kind: String,
    pub known_project_root: Option<String>,
    pub automatic_project_root: String,
    pub viewer_root: String,
}

/// Result of resolving a file or folder supplied by the operating-system shell.
/// The request is always a local path; Code Hangar never accepts a URL here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenTargetPreparation {
    pub input_path: String,
    pub target_kind: String,
    pub project_root: String,
    pub project_id: i64,
    pub root_id: i64,
    pub node_id: Option<i64>,
    pub scan_job_id: Option<String>,
    pub scan_already_running: bool,
    pub open_mode: String,
    pub temporary: bool,
    /// The folder is registered but paused: it is reused as it is and not
    /// scanned, so the caller must not start a scan or an AI-app refresh.
    #[serde(default)]
    pub scan_paused: bool,
}

/// Atomic outcome of asking the resident scanner to refresh a prepared
/// shell-open root. `started_here` is authoritative ownership information from
/// the same admission decision that created or reused `job_id`; callers must not
/// infer it from an earlier root snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenTargetScanStart {
    pub job_id: String,
    pub started_here: bool,
}

/// Current per-user Windows shell registration. These are preferences, not
/// claims that Windows has made Code Hangar the user's default Markdown app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ShellIntegrationStatus {
    pub available: bool,
    pub markdown_registered: bool,
    pub context_menu_registered: bool,
    /// Whether the current user's Code Hangar Run entry is present. Ownership
    /// is reported separately so another installed edition is never shown as
    /// disabled while Windows is still launching it.
    pub run_at_login: bool,
    pub run_at_login_owned_by_current_edition: bool,
    pub run_at_login_owner_executable: Option<String>,
    /// Resident refresh is part of the desktop base build and stays local-only.
    pub background_refresh_enabled: bool,
    /// Closing the main window hides it while the tray process remains alive.
    pub close_to_tray: bool,
    pub owned_by_current_edition: bool,
    pub default_guide_pending: bool,
    pub owner_executable: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SystemResourceProfile {
    pub logical_cpu_count: u64,
    pub total_memory_bytes: Option<u64>,
    pub available_memory_bytes: Option<u64>,
    pub gpu_acceleration: String,
    pub dedicated_vram_bytes: Option<u64>,
    pub plans: Vec<PerformanceModePlan>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceModePlan {
    pub mode: String,
    pub label: String,
    pub cpu_threads: u64,
    pub process_priority: String,
    pub scan_batch_size: u64,
    pub memory_budget_bytes: Option<u64>,
    pub notes: Vec<String>,
}

/// Live, local-only snapshot of how much of this machine Code Hangar itself is
/// using right now. Sampled from the current process; no network or telemetry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProcessResourceUsage {
    pub cpu_percent: f64,
    pub logical_cpu_count: u64,
    pub memory_working_set_bytes: Option<u64>,
    pub memory_private_bytes: Option<u64>,
    pub total_memory_bytes: Option<u64>,
    pub available_memory_bytes: Option<u64>,
    pub gpu_summary: String,
    pub gpu_usage_percent: Option<f64>,
    pub sampled: bool,
}

/// The user's configured AI Assist provider (connector edition only). Persisted in the
/// encrypted settings table — NEVER the API key, which lives only in the OS keychain. `mode`
/// is `off` (default — nothing leaves the machine), `local` (a loopback model server), or
/// `api` (an external endpoint the user configures). `format` is the wire protocol:
/// `chat_completions` (the Chat Completions–compatible standard most local servers and API
/// providers speak) or `messages_api`. No provider is ever hardcoded as a default.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderConfig {
    pub mode: String,
    pub base_url: String,
    pub model: String,
    pub format: String,
}

/// One General AI option's own saved details. `base_url` is the server address for `local`, the service
/// address for `api` and the path of the installed Codex program for `codex`. Never a key.
/// Fields a newer build adds are ignored, so its record still loads here with every option kept.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GeneralAiOption {
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub format: String,
}

impl GeneralAiOption {
    /// Nothing was ever saved for this option.
    pub fn is_empty(&self) -> bool {
        self.base_url.trim().is_empty() && self.model.trim().is_empty()
    }
}

/// General AI's three options, each with its own saved details, and which one is active
/// (`off`, `local`, `api` or `codex`). Switching the active option never changes or clears
/// another option's details, and the online service's key (kept in the credential vault, bound
/// to the origin it was saved for) stays saved while another option is active.
///
/// `AiProviderConfig` is the ACTIVE option seen alone: the shape every sender resolves, and the
/// shape a build from before this record wrote (`ai_provider_mode|base_url|model|format`).
/// Fields a newer build adds are ignored (see `GeneralAiOption`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GeneralAiSettings {
    pub active: String,
    #[serde(default)]
    pub local: GeneralAiOption,
    #[serde(default)]
    pub online: GeneralAiOption,
    #[serde(default)]
    pub codex: GeneralAiOption,
}

impl Default for GeneralAiSettings {
    fn default() -> Self {
        Self {
            active: "off".into(),
            local: GeneralAiOption::default(),
            online: GeneralAiOption::default(),
            codex: GeneralAiOption::default(),
        }
    }
}

impl GeneralAiSettings {
    /// The saved details of one option (`local`, `api` or `codex`); `None` for `off` or a mode
    /// this build doesn't know.
    pub fn option(&self, mode: &str) -> Option<&GeneralAiOption> {
        match mode {
            "local" => Some(&self.local),
            "api" => Some(&self.online),
            "codex" => Some(&self.codex),
            _ => None,
        }
    }

    fn option_mut(&mut self, mode: &str) -> Option<&mut GeneralAiOption> {
        match mode {
            "local" => Some(&mut self.local),
            "api" => Some(&mut self.online),
            "codex" => Some(&mut self.codex),
            _ => None,
        }
    }

    /// The active option alone, as every sender resolves it. `off` (or a mode this build doesn't
    /// know) carries no address, so nothing can be sent from it.
    pub fn active_config(&self) -> AiProviderConfig {
        match self.option(&self.active) {
            Some(option) => AiProviderConfig {
                mode: self.active.clone(),
                base_url: option.base_url.clone(),
                model: option.model.clone(),
                format: if option.format.is_empty() {
                    default_format(&self.active).into()
                } else {
                    option.format.clone()
                },
            },
            None => AiProviderConfig {
                mode: self.active.clone(),
                base_url: String::new(),
                model: String::new(),
                format: "chat_completions".into(),
            },
        }
    }

    /// Save `config` as its option's details and make that option active. `off` only turns
    /// General AI off: every option keeps its details.
    pub fn apply(&mut self, config: &AiProviderConfig) {
        self.active = config.mode.clone();
        if let Some(option) = self.option_mut(&config.mode) {
            *option = GeneralAiOption {
                base_url: config.base_url.clone(),
                model: config.model.clone(),
                format: config.format.clone(),
            };
        }
    }

    /// The settings a build from before this record saved (one option only), losslessly: that
    /// option keeps every field and stays active; the other two start empty.
    pub fn from_single(config: &AiProviderConfig) -> Self {
        let mut settings = Self::default();
        settings.apply(config);
        settings
    }
}

fn default_format(mode: &str) -> &'static str {
    if mode == "codex" {
        "codex_oauth"
    } else {
        "chat_completions"
    }
}

/// General AI's online-service key as Settings shows it. Never the key.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GeneralAiKeyState {
    /// A key is saved for General AI (for whichever service).
    pub saved: bool,
    /// The host the saved key was saved for; `None` when none is saved, or when a key saved by
    /// an earlier build was never tied to a service (it is sent nowhere until the person
    /// confirms which service it is for, or types it again).
    pub saved_for: Option<String>,
    /// The saved key belongs to the online service address saved now, so it is used when the
    /// person chooses the online service.
    pub for_online_service: bool,
    /// Every service General AI keeps a key for (a list: changing the address never loses one).
    #[serde(default)]
    pub saved_hosts: Vec<String>,
}

/// Everything Settings › AI assistance › General AI shows: the three options side by side, the
/// active one, and the online service's key state. Never a key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GeneralAiOptionsView {
    pub active: String,
    pub local: GeneralAiOption,
    pub online: GeneralAiOption,
    pub codex: GeneralAiOption,
    /// The host of the saved online service address, if one is saved.
    pub online_host: Option<String>,
    pub key: GeneralAiKeyState,
}

/// The Second opinion settings saved before the two AI entries existed (the
/// `jev_decision_provider_v2` record). Code Hangar now reads `SecondOpinionConfig`; this shape is
/// only migrated from, and written next to it as a projection an earlier build can read.
/// Existing generative configuration never populates this capability or grants consent to send
/// decision evidence.
///
/// `mode` is one of `disabled`, `jev` (TypeSafe's fixed service), `jev_compatible` (a
/// service at an address the user chooses that speaks Jev's wire API; `base_url` holds that
/// address and `model` an optional model name) or `explain_ai` (the AI the user set up for
/// Explain with AI; `base_url` and `model` stay empty). `model` is optional on the wire so a
/// config saved before it existed (`{"mode":"jev","baseUrl":…}`) keeps loading unchanged, and
/// a config without one serializes exactly as before.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DecisionProviderConfig {
    pub mode: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}
impl Default for DecisionProviderConfig {
    fn default() -> Self {
        Self {
            mode: "disabled".into(),
            base_url: String::new(),
            model: String::new(),
        }
    }
}

/// Second opinion settings with the two AI entries. Existing generative configuration never populates this
/// capability or grants consent to send decision evidence, and no key is ever stored here.
///
/// `source` is the entry Second opinion asks unless the person picks the other one for an ask:
/// `off`, `jev` or `general` (General AI, the provider set up for Explain with AI). `jev` says
/// where Jev runs, whether or not Jev is the saved default; `None` means Jev isn't set up.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecondOpinionConfig {
    pub source: String,
    #[serde(default)]
    pub jev: Option<JevEntryConfig>,
}
impl Default for SecondOpinionConfig {
    fn default() -> Self {
        Self {
            source: "off".into(),
            jev: None,
        }
    }
}

/// Where Jev runs. `runs_at` is `typesafe` (fixed endpoint and model), `openrouter` (fixed
/// endpoint and model) or `address` (a Jev-compatible server at `address`, asked for `model`,
/// or for the default name when `model` is empty). `address` and `model` stay empty for the
/// two fixed places.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JevEntryConfig {
    pub runs_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

/// The entries Second opinion can ask by default.
pub const SECOND_OPINION_SOURCES: [&str; 3] = ["off", "jev", "general"];
/// The places Jev can run.
pub const JEV_RUNS_AT: [&str; 3] = ["typesafe", "openrouter", "address"];

impl SecondOpinionConfig {
    /// Settings saved before the two entries existed, mapped without guessing: `jev` becomes
    /// Jev at TypeSafe (its address was always the fixed one), `jev_compatible` becomes Jev at
    /// another address with the same address and model name (an address on openrouter.ai stays
    /// an address: it keeps its own key and is never turned into Jev at OpenRouter),
    /// `explain_ai` becomes General AI, and `disabled` or anything unknown becomes off.
    pub fn from_legacy(legacy: &DecisionProviderConfig) -> Self {
        match legacy.mode.trim() {
            "jev" => Self {
                source: "jev".into(),
                jev: Some(JevEntryConfig {
                    runs_at: "typesafe".into(),
                    address: String::new(),
                    model: String::new(),
                }),
            },
            "jev_compatible" => Self {
                source: "jev".into(),
                jev: Some(JevEntryConfig {
                    runs_at: "address".into(),
                    address: legacy.base_url.clone(),
                    model: legacy.model.clone(),
                }),
            },
            "explain_ai" => Self {
                source: "general".into(),
                jev: None,
            },
            _ => Self::default(),
        }
    }

    /// A saved source this version doesn't know loads as off, and a place for Jev it doesn't
    /// know as Jev not set up, so nothing is sent on a guess.
    pub fn normalized(self) -> Self {
        let jev = self
            .jev
            .filter(|jev| JEV_RUNS_AT.contains(&jev.runs_at.as_str()));
        let source = if SECOND_OPINION_SOURCES.contains(&self.source.as_str())
            && (self.source != "jev" || jev.is_some())
        {
            self.source
        } else {
            "off".into()
        };
        Self { source, jev }
    }
}

/// One reachable OpenAI-compatible server found by an explicit loopback-only discovery scan.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiLocalProviderCandidate {
    pub label: String,
    pub base_url: String,
    pub format: String,
    pub models: Vec<String>,
}

/// Literal provider request disclosure assembled from freshly gated content. The compact JSON is
/// exactly the body sent by `hangar-ai`; authentication headers are never included.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiSendDisclosure {
    pub method: String,
    pub url: String,
    pub request_body: String,
    pub fallback_request_body: Option<String>,
    pub transport: String,
    pub mode: String,
    pub model: String,
    pub format: String,
    pub send_chars: u64,
    pub est_tokens: u64,
}

/// An optional AI-enriched project summary (connector edition). Built from the SAME local context
/// the no-network summary uses, then sent to the user's configured provider through the secret
/// send-gate. Off unless the user has configured a provider and asked for it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiProjectSummary {
    pub summary: String,
    /// Rough token estimate of the context that was sent (chars / 4), for a cost hint.
    pub estimated_input_tokens: u64,
    /// The model that produced the summary (from the configured provider).
    pub model: String,
}

/// One deterministic, language-aware section of a file offered by the guided
/// walkthrough. The id and snippet hash are derived from the current gated
/// bytes; a stale webview cannot use either to select different content.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiWalkthroughSection {
    pub id: String,
    pub title: String,
    pub start_line: u64,
    pub end_line: u64,
    pub snippet_hash: String,
    pub send_chars: u64,
    pub context_bytes: u64,
    pub est_tokens: u64,
}

/// Local-only walkthrough composition preview. `blocked` is populated by the
/// same path/content gate used immediately before a provider send.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiWalkthroughPreview {
    pub blocked: Vec<String>,
    pub language: String,
    pub sections: Vec<AiWalkthroughSection>,
    pub default_section_ids: Vec<String>,
    pub send_chars: u64,
    pub est_tokens: u64,
    pub source_chars: u64,
    pub max_batch_bytes: u64,
    pub truncated: bool,
}

/// One bounded, section-scoped follow-up answer. Conversation state is held in
/// memory only and is never added to the durable catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiFollowUpResult {
    pub conversation_id: String,
    pub section_id: String,
    pub turn: u8,
    pub remaining_turns: u8,
    pub answer: String,
}

/// A canonical learning term. The encrypted catalog stores exactly these three
/// fields (plus database timestamps), never source text or file paths.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiGlossaryEntry {
    pub term: String,
    pub definition: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiGlossaryState {
    pub enabled: bool,
    pub seeds: Vec<AiGlossaryEntry>,
    pub entries: Vec<AiGlossaryEntry>,
}

/// A user's local note attached to an exact source selection. `anchor_state` is
/// recomputed from fresh authorized bytes when listed: current, moved,
/// ambiguous, stale, or unchecked.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeAnnotation {
    pub id: i64,
    pub node_id: i64,
    pub snippet_hash: String,
    pub line_start: u64,
    pub line_end: u64,
    pub note: String,
    pub anchor_state: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub source: String,
    pub context_count: i64,
    pub pinned: bool,
    pub protected_level: Option<String>,
    pub scan_state: String,
    pub scan_root_id: Option<i64>,
    /// The name the user gave this project in the Antigravity (Gemini) IDE, when it
    /// differs from the folder basename. Surfaced as a "named: …" label. Enriched by
    /// the API layer from the Antigravity registry; the DB layer leaves it `None`.
    #[serde(default)]
    pub antigravity_name: Option<String>,
    /// Whether this project is "current" in the app that owns it — i.e. its root
    /// appears in a recent app-activity signal (e.g. the Antigravity summaries proto,
    /// or a Claude `lastSessionModified`). Lets the frontend keep a project Active
    /// even when no parsed session links to it (the ExampleProj case: its conversations are
    /// `.pb`, never the `.db` the app parses). Serialized as `isCurrent`. The DB layer
    /// sets `false`; the API layer flips it `true` from the per-app signals.
    #[serde(default)]
    pub is_current: bool,
    /// The source app that owns this project (e.g. `"codex"`, `"claude"`, `"cursor"`,
    /// `"antigravity"`, `"hermes"`), for showing an app badge. Derived by the API
    /// layer from the registry that owns the path (the most specific deliberate one
    /// when several match). The DB layer leaves it `None`.
    #[serde(default)]
    pub app: Option<String>,
    /// Every app whose registry/sessions claim this project root (the primary `app`
    /// plus any others it is also used in). Lets the app FILTER find a project under
    /// each of its apps even though the badge shows only the primary. The DB layer
    /// leaves it empty; the API layer fills it. Serialized as `apps`.
    #[serde(default)]
    pub apps: Vec<String>,
}

/// A local, no-network "what this project is" card built from a project's README,
/// top-level markdown, and manifest files. Heuristic and read-only; the connector
/// edition can later enrich it with an AI summary using the same on-disk context.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContextSummary {
    /// Detected stacks/types, e.g. `["Node.js", "Rust"]`. Empty when nothing recognized.
    pub kinds: Vec<String>,
    /// The README's first heading (its title), if a README was found.
    pub readme_title: Option<String>,
    /// A short excerpt — the README's first meaningful paragraph, length-bounded.
    pub readme_excerpt: Option<String>,
    /// Suggested run commands inferred from the manifests, e.g. `["npm run dev"]`.
    pub run_commands: Vec<String>,
    /// The manifest files detected at the project root (package.json, Cargo.toml, …).
    pub manifest_files: Vec<String>,
    /// Top-level markdown file names found (README first).
    pub markdown_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetail {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub source: String,
    pub context_count: i64,
    pub protected_level: Option<String>,
    pub scan_state: String,
    pub scan_root_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NavItem {
    pub id: i64,
    pub project_id: i64,
    pub node_id: Option<i64>,
    pub parent_nav_id: Option<i64>,
    pub path: String,
    pub display_path: String,
    pub display_name: String,
    pub item_kind: String,
    pub priority: i64,
    pub is_context: bool,
    pub is_markdown: bool,
    pub is_sensitive: bool,
    pub protected_level: Option<String>,
    pub child_count: i64,
    pub fully_scanned: bool,
    pub collapse_default: bool,
    pub scan_error: Option<String>,
    pub aggregate_apparent_bytes: Option<u64>,
    pub aggregate_allocated_bytes: Option<u64>,
    pub aggregate_physical_bytes: Option<u64>,
    pub aggregate_bytes_partial: bool,
    /// True when Windows reports an online-only Cloud Files placeholder. Its
    /// metadata is present, but Code Hangar has not opened or indexed its body.
    #[serde(default)]
    pub cloud_only: bool,
    /// Last-modified time of the underlying node as a Unix-epoch-seconds string
    /// (read from the already-scanned `node` table; never a fresh disk read).
    /// `None` for rows without a node or a stored mtime. Powers the file-tree
    /// "sort by date" control.
    pub modified_at: Option<String>,
    pub children: Vec<NavItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NavChildrenPage {
    pub items: Vec<NavItem>,
    pub total: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FolderExplanation {
    pub nav_id: i64,
    pub project_id: i64,
    pub display_path: String,
    pub display_name: String,
    pub item_kind: String,
    pub classification: String,
    pub confidence: String,
    pub summary: String,
    pub signals: Vec<String>,
    pub caveats: Vec<String>,
    pub child_count: i64,
    pub apparent_bytes: Option<u64>,
    pub allocated_bytes: Option<u64>,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
    pub protected_level: Option<String>,
    pub fully_scanned: bool,
    pub scan_error: Option<String>,
}

/// Handle returned when an investigation starts: the ad-hoc root + the scan job to poll.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InvestigationHandle {
    pub root_id: i64,
    pub job_id: String,
    pub path: String,
}

/// A registered project related to an investigated folder by path (the reverse lookup).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InvestigationOwner {
    /// "inside-project" (the folder is inside this project), "contains-project" (this
    /// registered project lives inside the folder), or "same-path".
    pub relation: String,
    pub name: String,
    pub path: String,
}

/// Report for an investigated folder: what it is, who (if anyone) owns it, and its size.
/// Carries `root_node_id` so the same mutation backup/move/delete pipeline can act on it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FolderInvestigation {
    pub root_id: i64,
    pub root_node_id: Option<i64>,
    pub path: String,
    pub explanation: Option<FolderExplanation>,
    pub owners: Vec<InvestigationOwner>,
    pub is_orphan: bool,
    pub file_count: u64,
    pub total_bytes: u64,
    pub has_git: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextFile {
    pub nav_id: i64,
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub display_name: String,
    pub priority: i64,
    pub context_rank: i64,
    pub context_group: String,
    pub recommendation_reason: String,
    pub recommended: bool,
    pub is_sensitive: bool,
    pub protected_level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FilePreview {
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub display_path: String,
    pub display_name: String,
    pub mode: PreviewMode,
    pub state: PreviewState,
    pub file_kind: FileKind,
    pub size_bytes: Option<u64>,
    pub truncated: bool,
    pub preview_limit_bytes: u64,
    pub system_error_code: Option<i64>,
    pub was_revealed: bool,
    pub source: Option<String>,
    pub rendered_html: Option<String>,
    pub blocked_reason: Option<String>,
    pub headings: Vec<String>,
    pub links: Vec<MarkdownLink>,
    /// How the shown text was decoded from the file's bytes: `"utf-8"`,
    /// `"utf-8-bom"`, `"utf-16le"`, `"utf-16be"`, `"windows-1252"` or
    /// `"not-utf-8"` (invalid UTF-8 shown with replacement characters). Only
    /// the two UTF-8 values can be edited. `None` when no text was read.
    #[serde(default)]
    pub text_encoding: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownLink {
    pub label: String,
    pub target: String,
    pub is_remote: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NodeRelationship {
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub display_name: String,
    pub item_kind: String,
    pub kind: String,
    pub confidence: String,
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelationshipIssue {
    pub node_id: i64,
    pub project_id: i64,
    pub kind: String,
    pub confidence: String,
    pub target: String,
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NodeRelationships {
    pub node_id: i64,
    pub project_id: i64,
    pub outgoing: Vec<NodeRelationship>,
    pub incoming: Vec<NodeRelationship>,
    pub issues: Vec<RelationshipIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub display_name: String,
    pub item_kind: String,
    pub graph_kind: String,
    pub confidence: String,
    pub details: Vec<String>,
    pub physical_bytes: Option<u64>,
    pub protected_or_sensitive: bool,
    pub shared_project_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub source_node_id: i64,
    pub target_node_id: i64,
    /// Project membership that produced this edge. Synthetic graph-only edges
    /// such as project containment and duplicate warnings have no persisted
    /// source membership and therefore leave this unset.
    #[serde(default)]
    pub source_project_id: Option<i64>,
    pub kind: String,
    pub confidence: String,
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GraphIssue {
    pub node_id: i64,
    pub project_id: Option<i64>,
    #[serde(default)]
    pub source_path: Option<String>,
    pub kind: String,
    pub confidence: String,
    pub target: String,
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GraphMap {
    pub project_id: i64,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub issues: Vec<GraphIssue>,
    pub total_nodes: i64,
    pub total_edges: i64,
    pub total_issues: i64,
    pub partial: bool,
}

/// One project folder whose saved links may be out of date. Only the File links
/// page reads this: it shows the links anyway and says so. Nothing that leads to a
/// delete, move or backup reads it; those keep refusing while any scan is unfinished.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OutOfDateLinkScan {
    pub scan_root_id: i64,
    pub project_id: Option<i64>,
    /// The folder's name as the project list shows it (never a file inside it).
    pub name: String,
    /// `changed` (the folder changed after its last full scan), `not_fully_scanned`
    /// (its last scan didn't finish), `part_unreadable` (a scan finished but left an
    /// item it couldn't read), `missing` (the folder isn't there) or `unreachable` (it
    /// can't be opened right now: access denied, or a drive that answers with an error).
    pub reason: String,
    /// For `part_unreadable`: one plain sentence saying which item couldn't be read and
    /// why. A private or protected item is never named, and recorded scanner text is
    /// never copied (only Code Hangar's own known texts, as plain phrases).
    pub detail: Option<String>,
    /// Whether scanning the folder again can bring its links up to date. False for a
    /// missing or unreachable folder and for an item a scan reads the same way every
    /// time (an item limit); true for a file Windows didn't let it read or that changed
    /// while being read, which a re-scan may read.
    pub rescan_helps: bool,
}

/// The File links page's map: the project's links as Code Hangar saved them, and
/// the project folders whose links may be out of date. Display only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileLinksMap {
    #[serde(flatten)]
    pub map: GraphMap,
    /// Always the folders whose scan didn't finish (from Code Hangar's list). The disk
    /// look (changed, missing) runs only when `folders_checked`; a "Load all items"
    /// batch skips it and the page keeps those entries from the first load.
    pub out_of_date_scans: Vec<OutOfDateLinkScan>,
    pub folders_checked: bool,
}

/// One file's links for the File links page and the file details, and whether they
/// were read as last saved (some scan unfinished, nothing rebuilt), so the page holds
/// back "no links" and marks them, whichever read came first.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileLinksRelationships {
    #[serde(flatten)]
    pub relationships: NodeRelationships,
    pub as_last_saved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanCandidate {
    pub node_id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub path: String,
    pub display_name: String,
    pub confidence: String,
    pub reason: String,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanCandidates {
    pub candidates: Vec<OrphanCandidate>,
    pub total: i64,
    /// Projects in the search's scope that it could not look at, because their file links
    /// aren't worked out (a scan marks them to be worked out again). Never silent: the
    /// window says how many, and how to check them.
    #[serde(default)]
    pub projects_not_checked: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanStatus {
    pub node_id: i64,
    pub project_id: i64,
    pub evaluated: bool,
    pub is_candidate: bool,
    pub candidate_kind: Option<String>,
    pub confidence: Option<String>,
    pub reason: Option<String>,
    pub incoming_references: i64,
    pub protected_or_sensitive: bool,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LostProjectCandidate {
    pub project_id: i64,
    pub node_id: Option<i64>,
    pub nav_id: Option<i64>,
    pub candidate_kind: String,
    pub display_name: String,
    pub path: String,
    pub confidence: String,
    pub reason: String,
    pub signals: Vec<String>,
    pub apparent_bytes: u64,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LostProjectCandidates {
    pub candidates: Vec<LostProjectCandidate>,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateMember {
    pub node_id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub path: String,
    pub display_name: String,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub id: i64,
    pub size_bytes: u64,
    pub hash_partial: String,
    pub confidence: String,
    pub reason: String,
    pub member_count: u64,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
    pub members: Vec<DuplicateMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateCandidates {
    pub groups: Vec<DuplicateGroup>,
    pub total: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmedDuplicateGroup {
    pub full_hash: String,
    pub size_bytes: u64,
    pub member_count: usize,
    pub reclaimable_bytes: u64,
    pub confidence: String,
    pub members: Vec<DuplicateMember>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateConfirmation {
    pub target_node_id: i64,
    #[serde(default)]
    pub confirmed_groups: Vec<ConfirmedDuplicateGroup>,
    #[serde(default)]
    pub checked_files: usize,
    #[serde(default)]
    pub bytes_hashed: u64,
    #[serde(default)]
    pub reclaimable_bytes: u64,
    #[serde(default)]
    pub partial: bool,
}

/// Live progress of an on-demand full-hash duplicate confirmation. `total_*` are the denominators
/// known up front (the candidate group); `*_hashed`/`checked_files` climb as files are verified.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateConfirmProgress {
    pub checked_files: u64,
    pub total_files: u64,
    pub bytes_hashed: u64,
    pub total_bytes: u64,
}

/// Status of an on-demand duplicate-confirmation job. Full-hash verification streams every byte of
/// each candidate, so it runs on a background thread the user can watch (progress) and cancel.
/// Mirrors the plan-preview job lifecycle: running → completed | cancelled | failed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateConfirmStatus {
    pub job_id: String,
    /// `running` | `cancelling` | `completed` | `cancelled` | `failed`.
    pub state: String,
    pub target_node_id: i64,
    pub message: String,
    pub error: Option<String>,
    pub progress: DuplicateConfirmProgress,
    pub result: Option<DuplicateConfirmation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverySignal {
    pub kind: String,
    pub label: String,
    pub detail: Option<String>,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverySourceHit {
    /// A metadata time/file limit prevented exhaustive reading of this source.
    #[serde(default)]
    pub scan_limited: bool,
    /// Set only with `scan_limited`: something that could be a conversation the report
    /// would list was left unread, so the conversation list may be incomplete. When
    /// `scan_limited` is set without it, only project folders may be missing: no
    /// conversation the report would list was left unread (agent chats that a report
    /// leaves out don't count).
    #[serde(default)]
    pub conversations_may_be_missing: bool,
    /// Set only with `scan_limited`: the source's time budget ran out, rather than it
    /// holding more files, folders or rows than one scan reads.
    #[serde(default)]
    pub ran_out_of_time: bool,
    pub source_kind: String,
    pub source_label: String,
    pub path: String,
    pub exists: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDiscoveryCandidate {
    pub path: String,
    pub display_name: String,
    pub project_kind: String,
    pub confidence: String,
    pub score: u64,
    pub source_kinds: Vec<String>,
    pub signals: Vec<DiscoverySignal>,
    pub already_registered: bool,
    pub existing_project_id: Option<i64>,
    pub overlap_kind: String,
    pub nested_under_registered: Option<String>,
    pub contains_registered_roots: Vec<String>,
    pub estimated_files: Option<u64>,
    pub estimated_bytes: Option<u64>,
    pub estimate_partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionDiscoveryCandidate {
    pub path: String,
    pub display_name: String,
    pub source_kind: String,
    pub source_label: String,
    pub session_kind: String,
    pub confidence: String,
    pub linked_project_paths: Vec<String>,
    pub linked_registered_project_ids: Vec<i64>,
    pub association: String,
    /// Source-file last-modified time in epoch milliseconds, when stat succeeds.
    /// Used by the UI to sort sessions (and their projects) by recency.
    #[serde(default)]
    pub modified_ms: Option<i64>,
}

/// Bounded, read-only, secret-redacted preview of a local session/transcript
/// file so the user can read what a conversation referenced without leaving the
/// app. Transient: never written to SQLite, FTS or logs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionPreview {
    pub path: String,
    pub display_name: String,
    pub session_kind: String,
    pub size_bytes: u64,
    /// Maximum source/transcript bytes requested for this response. The initial
    /// preview is bounded; the UI can explicitly request a larger cumulative
    /// window or the complete session.
    #[serde(default)]
    pub preview_limit_bytes: u64,
    pub truncated: bool,
    /// The raw Source view may remain a bounded disk window even after the full
    /// readable conversation has been streamed and assembled.
    #[serde(default)]
    pub source_truncated: bool,
    pub text: String,
    /// Optional conversation-only JSONL window used by the readable view. The
    /// raw bounded window stays in `text` so Source remains an honest disk view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_text: Option<String>,
    pub redacted_count: u32,
    pub revealed: bool,
    /// File created / last-modified time in epoch milliseconds, when the platform
    /// and filesystem report it. Shown in the File details panel.
    #[serde(default)]
    pub created_ms: Option<i64>,
    #[serde(default)]
    pub modified_ms: Option<i64>,
}

/// A deterministic, read-only reconstruction of file changes recorded in one
/// local AI session. This is evidence from the transcript, not a claim about the
/// current working tree.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionChangeSet {
    pub path: String,
    pub source_kind: String,
    pub coverage: SessionChangeCoverage,
    pub files: Vec<SessionFileChange>,
    pub edit_count: u64,
    pub added_lines: u64,
    pub removed_lines: u64,
    pub redacted_count: u32,
    pub parsed_records: u64,
    pub omitted_records: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionChangeCoverage {
    /// `full`, `direct_edits`, or `none`. Kept as a string so new transcript
    /// sources can add honest intermediate levels without breaking old clients.
    pub level: String,
    pub label: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileChange {
    pub path: String,
    pub edits: Vec<SessionChangeEdit>,
    pub added_lines: u64,
    pub removed_lines: u64,
    /// Best-effort comparison against the current inventoried file. `None`
    /// means no project-root-authorized comparison was requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reality: Option<SessionFileReality>,
    /// Set in saved Git changes when the file had other names (hard links) as they were saved: its
    /// text may be of another project's file, and the disk can't say so once the link is gone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub had_other_names: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionFileReality {
    /// `applied`, `reverted`, `drifted`, `file_missing`, or `unverified`.
    pub status: String,
    pub label: String,
    pub note: String,
    /// Epoch milliseconds when this compare-only label was evaluated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_ms: Option<i64>,
}

/// The user's durable "reviewed through here" marker for one project.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReviewCheckpoint {
    pub project_id: i64,
    pub reviewed_at: String,
    pub session_cutoff_ms: i64,
    /// Content-free identity for the set of undated local session records that
    /// was acknowledged at this checkpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undated_session_fingerprint: Option<String>,
    /// Fingerprint of the bounded local Git evidence at checkpoint time. This
    /// is comparison metadata, not a Git object id and never triggers network.
    pub git_fingerprint: Option<String>,
    /// Local Git HEAD observed when the user marked the project reviewed. It
    /// is used only as a validated local diff baseline; no remote is contacted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_head: Option<String>,
}

/// A normalized, secret-redacted session reconstruction retained in the
/// encrypted catalog so a review does not disappear when a tool rotates logs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLedgerEntry {
    pub id: i64,
    pub project_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<i64>,
    pub source_kind: String,
    pub source_ref: String,
    pub source_modified_ms: Option<i64>,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_entry_hash: Option<String>,
    #[serde(default)]
    pub entry_hash: String,
    #[serde(default)]
    pub encoded_bytes: u64,
    pub change_set: SessionChangeSet,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionChangeEdit {
    pub source: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
    /// Comparison of this recorded edit against the current authorized file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reality: Option<SessionFileReality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    pub hunks: Vec<SessionDiffHunk>,
    pub added_lines: u64,
    pub removed_lines: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionDiffHunk {
    pub header: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_start: Option<u64>,
    pub lines: Vec<SessionDiffLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionDiffLine {
    /// `context`, `added`, `removed`, or `note`.
    pub kind: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_line: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_line: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDiscoveryReport {
    pub candidates: Vec<ProjectDiscoveryCandidate>,
    pub sessions: Vec<SessionDiscoveryCandidate>,
    pub searched_locations: Vec<DiscoverySourceHit>,
    pub duration_ms: u64,
    pub total_candidates: u64,
    pub total_sessions: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PreviewMode {
    Rendered,
    Source,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PreviewState {
    Ready,
    Blocked,
    Missing,
    Unsupported,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Text,
    Markdown,
    Binary,
    Directory,
    Symlink,
    CloudPlaceholder,
    Unsupported,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuickOpenResult {
    pub node_id: i64,
    pub project_id: i64,
    pub label: String,
    pub path: String,
    pub item_kind: String,
    pub score: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DocumentHit {
    pub node_id: i64,
    pub project_id: i64,
    pub title: String,
    pub path: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSearchResult {
    pub hits: Vec<DocumentHit>,
    pub truncated: bool,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct PreviewPolicy {
    pub allow_sensitive_reveal: bool,
    pub relax_non_strong_protected_preview: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecentItem {
    pub node_id: i64,
    pub project_id: Option<i64>,
    pub item_kind: String,
    pub path: String,
    pub opened_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PinnedItem {
    pub node_id: i64,
    pub project_id: Option<i64>,
    pub item_kind: String,
    pub path: String,
    pub pinned_at: String,
}

/// A user (or, in a later phase, a connected AI app) comment attached to a
/// project, folder or file node. `source` is the channel/identity class ("user"
/// vs an agent client) and `author` the display name; both default to "user".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: i64,
    pub node_id: i64,
    pub project_id: Option<i64>,
    pub body: String,
    pub author: String,
    pub source: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Exact database-backed target and text shown by the native confirmation
/// before a local UI comment is attributed to the human user.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CommentAddNativeFacts {
    pub node_id: i64,
    pub project_id: Option<i64>,
    pub node_kind: String,
    pub node_path: String,
    pub node_name: String,
    pub body: String,
}

/// A connected AI app's pending REQUEST for an action it cannot perform itself.
/// Under "total control" the agent may only insert one of these; a human reviews
/// it and, on approval, the app performs it AS the user. `current_*` fields are
/// enrichment for the reviewer (the target comment's present state), not stored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentActionRequest {
    pub id: i64,
    pub agent_id: Option<i64>,
    pub agent_name: String,
    /// "comment_edit" | "comment_delete" | "read_body" | "backup_protected" |
    /// "move_to_holding" | "final_remove".
    pub kind: String,
    pub target_comment_id: Option<i64>,
    pub proposed_body: Option<String>,
    pub detail: Option<String>,
    /// "pending" | "approved" | "rejected".
    pub status: String,
    pub created_at: String,
    pub resolved_at: Option<String>,
    pub current_body: Option<String>,
    pub current_source: Option<String>,
    /// Generic target descriptor for non-comment kinds ("comment", "node", or a
    /// holding-area entry); None for the original comment kinds.
    #[serde(default)]
    pub target_kind: Option<String>,
    /// Generic target id (node id / quarantine-entry id); comment kinds use
    /// `target_comment_id` instead.
    #[serde(default)]
    pub target_id: Option<i64>,
    /// The target's resolved owning project (None for project-less targets).
    #[serde(default)]
    pub project_id: Option<i64>,
    /// Serialized kind-specific request payload (e.g. the app-built OperationPlan).
    #[serde(default)]
    pub payload_json: Option<String>,
    /// Outcome written at resolve (e.g. created backup/entry id, or an error).
    #[serde(default)]
    pub result_json: Option<String>,
    /// True when the target is outside the agent's grants — allowed, but the
    /// approval gate adds an extra cross-project authorization step.
    #[serde(default)]
    pub cross_scope: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScanRoot {
    pub id: i64,
    pub path: String,
    pub enabled: bool,
    pub last_scanned_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatcherStatus {
    pub generated_at_ms: u64,
    pub poll_interval_ms: u64,
    pub debounce_ms: u64,
    pub stale_projects: u64,
    pub changed_projects: u64,
    pub projects: Vec<WatcherProjectStatus>,
    pub focused: Option<FocusedWatcherStatus>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatcherProjectStatus {
    pub project_id: Option<i64>,
    pub scan_root_id: i64,
    pub name: String,
    pub path: String,
    pub state: String,
    pub reason: String,
    pub last_scanned_at: Option<String>,
    pub root_modified_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FocusedWatcherStatus {
    pub project_id: i64,
    pub state: String,
    pub changed_context_files: u64,
    pub current_node: Option<WatcherNodeStatus>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WatcherNodeStatus {
    pub node_id: i64,
    pub path: String,
    pub display_name: String,
    pub state: String,
    pub is_markdown: bool,
    pub is_context: bool,
    pub stored_mtime: Option<String>,
    pub live_mtime: Option<String>,
    pub stored_size: Option<u64>,
    pub live_size: Option<u64>,
}

/// A metadata-only file event recorded by the resident local change tracker.
/// Project files are never modified and file bodies are never copied into this
/// log; the encrypted inventory stores only path, timestamps and size signals.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeEvent {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub project_path: String,
    pub node_id: Option<i64>,
    pub path: String,
    pub display_name: String,
    /// `created`, `modified`, or `removed`.
    pub change_kind: String,
    pub observed_at: String,
    pub modified_at: Option<String>,
    pub size_bytes: Option<u64>,
    /// Local AI/editor applications currently associated with this project.
    /// Correlation is best-effort and is derived when the event is read.
    pub apps: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScanStatus {
    pub job_id: String,
    pub state: String,
    pub scan_phase: String,
    pub scanned_files: u64,
    pub indexed_documents: u64,
    pub started_at_ms: u64,
    pub phase_started_at_ms: u64,
    pub last_progress_at_ms: u64,
    pub updated_at_ms: u64,
    pub estimated_total_files: Option<u64>,
    pub estimated_total_bytes: Option<u64>,
    pub worker_count: Option<u64>,
    pub estimate_ms: Option<u64>,
    pub scan_ms: Option<u64>,
    pub body_read_ms: Option<u64>,
    pub persist_ms: Option<u64>,
    pub finalize_ms: Option<u64>,
    pub accounting_select_ms: Option<u64>,
    pub accounting_compute_ms: Option<u64>,
    pub accounting_update_ms: Option<u64>,
    pub partial: bool,
    pub root_ids: Vec<i64>,
    pub root_paths: Vec<String>,
    pub current_path: Option<String>,
    pub error: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedZone {
    pub id: i64,
    pub pattern_type: String,
    pub pattern: String,
    pub level: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileIdentity {
    pub size_apparent: Option<u64>,
    pub size_allocated: Option<u64>,
    pub modified_at: Option<String>,
    pub readonly: bool,
    pub is_symlink: bool,
    pub is_reparse: bool,
    pub reparse_kind: Option<String>,
    pub volume_id: Option<String>,
    pub inode_key: Option<String>,
    pub link_count: Option<u64>,
    pub inaccessible: bool,
    pub error: Option<String>,
}

impl FileIdentity {
    /// Which folder this is, without what changes whenever something inside it is
    /// saved (its modified time and sizes). A question about a folder is bound to
    /// this, so an editor saving a file there doesn't cancel the person's answer.
    pub fn folder_identity(&self) -> Self {
        Self {
            size_apparent: None,
            size_allocated: None,
            modified_at: None,
            link_count: None,
            ..self.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitRepoSummary {
    pub project_id: i64,
    pub has_git: bool,
    pub current_branch: Option<String>,
    pub head_ref: Option<String>,
    pub origin_url: Option<String>,
    pub metadata_error: Option<String>,
}

/// Return a passive Git remote suitable for encrypted storage, the renderer and
/// scoped connected-app reads. Git permits credentials in URL userinfo and in
/// query strings; neither is structural project evidence. Local-path remotes
/// can also disclose the Windows account name. Keep the useful host/repository
/// shape while dropping those values before they cross a trust boundary.
pub fn redact_git_remote_url(raw: &str) -> Option<String> {
    const OMITTED: &str = "[remote omitted]";
    const LOCAL: &str = "[local path]";

    let raw_value = raw.trim();
    if raw_value.is_empty() {
        return None;
    }
    if raw_value.len() > 4096 {
        return Some(OMITTED.to_string());
    }

    // Git accepts percent-escaped delimiters and secrets. Decode before any
    // structural decision so an encoded token, `@`, `?`, slash or control
    // character cannot cross the renderer/database boundary. Malformed escapes
    // are ambiguous and therefore fail closed.
    let decoded = match percent_decode_remote(raw_value) {
        Some(value) => value,
        None => return Some(OMITTED.to_string()),
    };
    if decoded.len() > 4096
        || decoded
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || is_unsafe_format_char(ch))
    {
        return Some(OMITTED.to_string());
    }
    let value = decoded.as_str();

    let lower = value.to_ascii_lowercase();
    let bytes = value.as_bytes();
    let drive_path = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if lower.starts_with("file:")
        || drive_path
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.starts_with("./")
        || value.starts_with("../")
        || value.starts_with("~/")
    {
        return Some(LOCAL.to_string());
    }

    let suffix_at = value.find(['?', '#']).unwrap_or(value.len());
    let without_suffix = &value[..suffix_at];
    let mut safe = if let Some(scheme_at) = without_suffix.find("://") {
        let scheme = &without_suffix[..scheme_at];
        let normalized_scheme = scheme.to_ascii_lowercase();
        if !matches!(
            normalized_scheme.as_str(),
            "http" | "https" | "ssh" | "git" | "git+ssh" | "ssh+git"
        ) {
            return Some(OMITTED.to_string());
        }
        let rest = &without_suffix[scheme_at + 3..];
        let authority_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let host = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        if !valid_remote_authority(host) {
            return Some(OMITTED.to_string());
        }
        format!("{}://{}{}", normalized_scheme, host, &rest[authority_end..])
    } else if without_suffix.contains("::") {
        // `ext::command ...` and similar Git remote helpers can embed commands,
        // key paths and arbitrary private arguments. They are not displayable
        // remote identities.
        return Some(OMITTED.to_string());
    } else if let Some((_, after)) = without_suffix.rsplit_once('@') {
        // SCP-style Git remotes (`git@host:owner/repo`) contain a transport
        // username. It is unnecessary to the UI and may instead be a token.
        if after.is_empty() || after.starts_with(['/', '\\']) {
            return Some(OMITTED.to_string());
        }
        if !looks_like_scp_remote(after) {
            return Some(OMITTED.to_string());
        }
        after.to_string()
    } else if looks_like_scp_remote(without_suffix) {
        without_suffix.to_string()
    } else {
        // Git also accepts bare and nested relative paths (`repo.git` and
        // `../client/private.git`). They have no host identity worth exposing
        // and can contain Windows account, client or project names.
        return Some(LOCAL.to_string());
    };

    if safe.is_empty() || contains_credential_shape(&safe) {
        safe = OMITTED.to_string();
    }
    Some(safe)
}

fn looks_like_scp_remote(value: &str) -> bool {
    let Some((host, path)) = value.split_once(':') else {
        return false;
    };
    !host.is_empty()
        && !path.is_empty()
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        && !path.starts_with(['/', '\\'])
        && !path.contains([':', '\\'])
        && !path
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || is_unsafe_format_char(ch))
}

fn valid_remote_authority(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    if let Some(bracketed) = value.strip_prefix('[') {
        let Some(closing) = bracketed.find(']') else {
            return false;
        };
        let address = &bracketed[..closing];
        let suffix = &bracketed[closing + 1..];
        return !address.is_empty()
            && address
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() || matches!(ch, ':' | '.'))
            && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_remote_port));
    }
    let (host, port) = value
        .rsplit_once(':')
        .map_or((value, None), |(host, port)| (host, Some(port)));
    !host.is_empty()
        && host
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        && port.is_none_or(valid_remote_port)
}

fn valid_remote_port(value: &str) -> bool {
    !value.is_empty() && value.len() <= 5 && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn percent_decode_remote(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            decoded.push(bytes[index]);
            index += 1;
            continue;
        }
        if index + 2 >= bytes.len() {
            return None;
        }
        let high = hex_value(bytes[index + 1])?;
        let low = hex_value(bytes[index + 2])?;
        let byte = (high << 4) | low;
        // Decoding a URL delimiter before splitting authority, path and suffix
        // changes the parse tree and can move credentials into the displayed
        // host/path. Percent itself is rejected to prevent a second decode pass.
        if matches!(byte, b'/' | b'\\' | b'@' | b'?' | b'#' | b':' | b'%')
            || byte <= 0x20
            || byte == 0x7f
        {
            return None;
        }
        decoded.push(byte);
        index += 3;
    }
    String::from_utf8(decoded).ok()
}

fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

fn is_unsafe_format_char(value: char) -> bool {
    matches!(
        value,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}'
    )
}

fn contains_credential_shape(value: &str) -> bool {
    const SHAPES: &[(&str, usize)] = &[
        ("github_pat_", 30),
        ("ghp_", 30),
        ("gho_", 30),
        ("ghs_", 30),
        ("glpat-", 18),
        ("hf_", 30),
        ("npm_", 30),
        ("gsk_", 32),
        ("xai-", 32),
        ("dop_v1_", 40),
        ("sk-", 24),
    ];
    let lower = value.to_ascii_lowercase();
    SHAPES.iter().any(|(prefix, minimum)| {
        lower.match_indices(prefix).any(|(offset, _)| {
            value[offset + prefix.len()..]
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
                .count()
                >= *minimum
        })
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFootprintSummary {
    pub project_id: i64,
    pub name: String,
    pub path: String,
    pub apparent_bytes: u64,
    pub allocated_bytes: Option<u64>,
    pub physical_bytes: Option<u64>,
    pub footprint_partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSummary {
    pub total_projects: u64,
    pub total_items: u64,
    pub context_files: u64,
    pub indexed_documents: u64,
    pub non_indexed_items: u64,
    pub partial_items: u64,
    pub git_projects: u64,
    pub sensitive_files: u64,
    pub protected_files: u64,
    pub scan_roots: u64,
    pub largest_projects: Vec<ProjectFootprintSummary>,
    pub stale_or_dirty: String,
    pub adapters_needing_review: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdapterSummary {
    pub id: i64,
    pub name: String,
    pub version: String,
    pub adapter_type: String,
    pub source: String,
    pub enabled: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SecurityStatus {
    pub outbound_network: String,
    pub mutation_executor: String,
    pub agent_ipc: String,
    pub active_features: Vec<String>,
    pub notes: Vec<String>,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationAgentSummary {
    pub id: i64,
    pub name: String,
    pub scopes: Vec<String>,
    pub project_ids: Vec<i64>,
    pub enabled: bool,
    pub created_at: String,
    pub last_seen_at: Option<String>,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationAgentActionFacts {
    pub action: String,
    pub agent: AutomationAgentSummary,
    pub comments_to_tombstone: u64,
    pub active_read_grants: u64,
    pub activity_entries: u64,
}

#[cfg(feature = "agent_automation")]
impl AutomationAgentActionFacts {
    /// What a revoke is bound to: which AI tool, not how busy it is. Revoking only
    /// removes access, so an app that keeps making calls while the Windows question
    /// is open (its last-seen time and activity count change) must still be revoked.
    pub fn revoke_identity(&self) -> (i64, &str, &str, bool) {
        (
            self.agent.id,
            self.agent.name.as_str(),
            self.agent.created_at.as_str(),
            self.agent.enabled,
        )
    }
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationCredential {
    pub agent: AutomationAgentSummary,
    pub token: String,
    pub endpoint: String,
    pub protocol: String,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationStatus {
    pub enabled: bool,
    pub endpoint: Option<String>,
    pub protocol: Option<String>,
    pub registered_agents: u64,
    pub message: String,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationActivityEntry {
    pub id: i64,
    pub agent_id: Option<i64>,
    pub agent_name: Option<String>,
    pub method: String,
    pub status: String,
    pub detail: String,
    pub created_at: String,
}

#[cfg(feature = "agent_automation")]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationReadGrant {
    pub id: i64,
    pub agent_id: i64,
    pub node_id: i64,
    pub expires_at_ms: i64,
    pub revoked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryOperation {
    pub id: i64,
    pub kind: String,
    pub status: String,
    pub target_node_id: Option<i64>,
    pub target_fingerprint: Option<String>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub error: Option<String>,
    pub total_items: u64,
    pub done_items: u64,
    pub pending_items: u64,
    pub failed_items: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryPending {
    pub enabled: bool,
    pub pending: bool,
    pub operations: Vec<RecoveryOperation>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryResolveResult {
    pub action: String,
    pub recovered_operations: u64,
    pub rolled_back_items: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationTokenResult {
    pub action: String,
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationValidationIssue {
    pub node_id: Option<i64>,
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationBackupSummary {
    pub backup_id: i64,
    pub manifest_path: String,
    pub total_bytes: u64,
    pub verified: bool,
    pub item_count: u64,
    /// Files a "Back up, then delete" backup left out because they couldn't be
    /// read, each with its reason in plain words. They have no copy in the
    /// backup, so the delete keeps them in place.
    #[serde(default)]
    pub not_backed_up: Vec<MutationValidationIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationMoveEntry {
    pub original_path: String,
    pub stored_path: Option<String>,
    pub outcome: String,
    pub bytes: u64,
    pub space_recovered: u64,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationMoveSummary {
    /// Reviewed content deliberately outside the concrete move remains in place.
    #[serde(default)]
    pub retained_content: bool,
    pub operation_id: i64,
    pub entries: Vec<MutationMoveEntry>,
    pub space_recovered: u64,
    pub moved: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Empty source directories removed after the move (recursive folder cleanup).
    pub removed_dirs: u64,
    /// Reparse points (junction/symlink) removed as links during an opt-in empty.
    pub removed_links: u64,
    /// The move was stopped at a file boundary. Everything counted above really
    /// happened and stays restorable; `not_reached` items were never touched.
    #[serde(default)]
    pub cancelled: bool,
    /// Plan items the move never reached because it was stopped.
    #[serde(default)]
    pub not_reached: u64,
    /// After a stop, items whose bytes were put back at their original path.
    /// The held copies are deliberately KEPT, so both copies exist.
    #[serde(default)]
    pub returned_to_origin: u64,
    /// Items whose original path was already occupied, so nothing was written
    /// there. Their held copies are untouched and still restorable by hand.
    #[serde(default)]
    pub return_blocked: u64,
    /// Items the return could not process at all. Nothing was given up for
    /// these either: their held copies are exactly as the move left them.
    #[serde(default)]
    pub return_failed: u64,
}

/// Read-only preview of what an opt-in "empty the folder completely" would include: the
/// sensitive/protected files (copied to the backup then removed) and the reparse links
/// (removed without following). Surfaced in the per-project confirmation.
/// What the running backup or move is doing right now, for the surface that
/// started it. Polled rather than pushed: these two engines stay synchronous on
/// a blocking worker and simply publish a snapshot between files. Absent when
/// nothing long is running.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationProgress {
    /// "backup" or "move".
    pub phase: String,
    pub done_items: u64,
    pub total_items: u64,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// The project-relative item the engine is on.
    pub current: String,
    /// A stop has been requested and takes effect at the next item boundary.
    pub cancelling: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct MutationProtectedPreview {
    pub protected: Vec<String>,
    pub reparse: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationRestoreSummary {
    pub entry_id: i64,
    pub outcome: String,
    pub original_path: String,
    pub restored_path: Option<String>,
    pub conflict_path: Option<String>,
    /// Scan-root path re-registered after a successful restore, when the original
    /// project folder exists again and was no longer in the catalog.
    #[serde(default)]
    pub reregistered_path: Option<String>,
    /// Scan-root id of `reregistered_path`, so the screen can start the normal
    /// scan for the project it put back on the list.
    #[serde(default)]
    pub reregistered_root_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationFinalRemoveSummary {
    pub entry_id: i64,
    pub freed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationLockInspection {
    pub path: String,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationActivityOperation {
    pub id: i64,
    pub kind: String,
    pub status: String,
    pub target_node_id: Option<i64>,
    pub target_fingerprint: Option<String>,
    /// Space this action freed on the files' own drive. A move to a recovery
    /// folder on the same drive is a rename and frees nothing, so this is 0
    /// for it; it is not the size of what the action handled.
    pub recovered_bytes: Option<u64>,
    /// The size of the files this action handled: the sum of the recorded
    /// sizes of its finished (`done`) items. For a move to a recovery folder,
    /// what was moved. `None` when no finished item recorded a size.
    #[serde(default)]
    pub done_item_bytes: Option<u64>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error: Option<String>,
    /// Only for Review & clean deletes and Recycle Bin sends
    /// (`delete_after_backup`, `delete_no_backup`, `recycle`): what the action
    /// recorded, read from its plan record and items. Absent for other kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_delete: Option<ReviewDeleteActivity>,
}

/// Past actions detail of one Review & clean delete or Recycle Bin send
/// (`ReviewDeleteActivity` in types.ts).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDeleteActivity {
    /// `backupThenDelete`, `recycleBin` or `noBackup`.
    pub mode: String,
    /// The reviewed folder (the plan record's target root).
    pub target_root: String,
    /// Files deleted, or for `recycleBin` sent to the Recycle Bin.
    pub done_files: u64,
    /// `recycleBin`: Recycle Bin items sent by this action.
    pub recycle_items: Option<u64>,
    /// `backupThenDelete`: the backup that holds the deleted files.
    pub backup: Option<ReviewDeleteActivityBackup>,
    /// The list was deleted past a link hold after explicit local human
    /// approval (AI Connector only): how many links stayed, and the compatible
    /// approval identity and time fields.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_hold_pass: Option<ReviewDeleteActivityLinkPass>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDeleteActivityLinkPass {
    pub links_kept: u32,
    pub answered_by: String,
    pub answered_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDeleteActivityBackup {
    pub id: i64,
    pub folder: String,
    /// The person deleted this backup in Recovery, so there is no folder to open.
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationActivityItem {
    pub id: i64,
    pub operation_id: i64,
    pub node_id: Option<i64>,
    pub action: String,
    pub from_path: Option<String>,
    pub to_path: Option<String>,
    pub bytes: Option<u64>,
    pub status: String,
    /// Why this item failed, in the executor's own words; `None` when it
    /// succeeded or was recorded before reasons were kept.
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationActivityBackup {
    pub id: i64,
    pub level: String,
    pub destination: String,
    pub manifest_path: String,
    pub total_bytes: Option<u64>,
    pub verified: bool,
    pub created_at: String,
    /// Recovery › Delete backup…: `deleting` (an earlier delete didn't
    /// finish) or `partial` (some copies stayed). `None` for a backup nobody
    /// started deleting; a deleted backup isn't listed at all.
    #[serde(default)]
    pub delete_state: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationStoredEntry {
    pub id: i64,
    pub operation_id: Option<i64>,
    pub original_path: String,
    pub stored_path: String,
    pub size: Option<u64>,
    pub file_count: Option<u64>,
    pub risk_level: Option<String>,
    pub backup_id: Option<i64>,
    pub space_recovered: u64,
    pub scheduled_delete_at: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationActivityLog {
    pub enabled: bool,
    pub operations: Vec<MutationActivityOperation>,
    pub items: Vec<MutationActivityItem>,
    pub backups: Vec<MutationActivityBackup>,
    #[serde(default)]
    pub backups_next_before_id: Option<i64>,
    #[serde(default)]
    pub operations_next_before_id: Option<i64>,
    /// Counts for the full history, independent of each section's current page.
    #[serde(default)]
    pub backups_total: u64,
    #[serde(default)]
    pub verified_backups_total: u64,
    #[serde(default)]
    pub operations_total: u64,
    #[serde(default)]
    pub failed_operations_total: u64,
    pub stored_entries: Vec<MutationStoredEntry>,
    #[serde(default)]
    pub stored_entries_next_before_id: Option<i64>,
    /// Files still in a recovery folder (`quarantined`), on EVERY page: the
    /// set Restore and Restore all act on. `stored_entries` is one page of at
    /// most `limit` entries of any status, so a count taken from it is a page
    /// count, not this total.
    #[serde(default)]
    pub restorable_entries_total: u64,
    /// Every recorded stored entry, any status, on every page.
    #[serde(default)]
    pub stored_entries_total: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditSnapshotSummary {
    pub id: i64,
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub origin: String,
    pub session_id: Option<String>,
    pub created_at: String,
    pub status: String,
    pub bytes: u64,
    pub blake3_before: String,
    pub blake3_after: Option<String>,
    pub restored_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditSnapshotRestoreResult {
    pub restored_snapshot_id: i64,
    pub safety_snapshot_id: i64,
    pub node_id: i64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiEditSessionSummary {
    pub session_id: String,
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub first_snapshot_id: i64,
    pub edit_count: u64,
    pub started_at: String,
    pub last_edit_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiRewriteProposal {
    pub proposal_id: String,
    pub session_id: String,
    pub node_id: i64,
    pub language: String,
    pub original: String,
    pub replacement: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiSuggestionApplyResult {
    pub node_id: i64,
    pub snapshot_id: i64,
    pub session_id: String,
    pub message: String,
}

/// A bounded, read-only review of one proposed in-app file change. The draft is
/// not persisted; applying still re-reads the file and enforces whole-file CAS.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileEditPreview {
    pub node_id: i64,
    pub project_id: i64,
    pub before_hash: String,
    pub after_hash: String,
    pub added_lines: u64,
    pub removed_lines: u64,
    pub hunks: Vec<SessionDiffHunk>,
    pub diff_truncated: bool,
    pub validation: EditValidationSummary,
    pub git_context: EditGitContext,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditValidationSummary {
    /// `passed` or `warning`. A blocking result is returned as an error instead
    /// of a preview that could accidentally be applied.
    pub status: String,
    pub label: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditGitContext {
    /// `clean`, `modified`, `staged`, `staged_and_modified`, `untracked`,
    /// `not_repository`, or `unavailable`.
    pub state: String,
    pub label: String,
    pub note: String,
    pub other_changed_files: u64,
}

/// What restoring one verified snapshot would change relative to the current
/// authorized file. This command never restores or writes anything.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditSnapshotComparison {
    /// Hash of the exact current bytes used to build the displayed diff.
    pub current_hash: String,
    pub snapshot_id: i64,
    pub node_id: i64,
    pub added_lines: u64,
    pub removed_lines: u64,
    pub hunks: Vec<SessionDiffHunk>,
    pub diff_truncated: bool,
    pub already_current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditableValueSet {
    pub node_id: i64,
    pub path: String,
    pub format: String,
    pub source_hash: String,
    pub values: Vec<EditableValue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EditableValue {
    pub id: String,
    pub path: String,
    pub label: String,
    pub kind: String,
    pub display_value: String,
    pub raw_value: String,
    pub start_byte: u64,
    pub end_byte: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValueEditRequest {
    pub value_id: String,
    pub expected_source_hash: String,
    pub expected_raw_value: String,
    pub new_value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValueEditResult {
    pub node_id: i64,
    pub snapshot_id: i64,
    pub source_hash: String,
    pub value: EditableValue,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionCheckItem {
    pub id: String,
    pub label: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionStaticCheckReport {
    pub node_id: i64,
    pub project_id: i64,
    pub path: String,
    pub status: String,
    pub checks: Vec<CorrectionCheckItem>,
    pub checked_at: String,
    pub executed_project_code: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCheckDefinition {
    pub id: String,
    pub label: String,
    pub command_label: String,
    pub manifest_path: String,
    pub fingerprint: String,
    pub approved: bool,
    pub approved_at: Option<String>,
    /// When this command was approved before but no longer matches, the date of that approval.
    /// The person approved something that has since changed (a new Code Hangar version, the
    /// executable, or the folder list the command may use), so the app says so instead of asking
    /// again as if they had never approved it.
    pub previous_approval_at: Option<String>,
    pub timeout_seconds: u64,
    pub memory_limit_mib: u64,
    pub process_limit: u32,
    pub risk_disclosure: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ControlledCheckRun {
    pub project_id: i64,
    pub node_id: i64,
    pub check_id: String,
    pub label: String,
    pub command_label: String,
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
    pub output_truncated: bool,
    pub rollback_snapshot_id: Option<i64>,
    pub rollback_available: bool,
    pub checked_at: String,
    pub limits_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// Cleanup-risk tier for a previewed operation item — how much review a future
/// backup / quarantine-move / delete of it would need. Green = safe
/// (temp/caches), Yellow = rebuildable, Orange = project-specific, Red =
/// shared/dangerous, Black = never touch (Protected Zones, secrets, system).
pub enum RiskTier {
    Green,
    Yellow,
    Orange,
    Red,
    Black,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoverableBytes {
    pub owned: u64,
    pub orphaned_on_removal: u64,
    pub total: u64,
    pub partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoverableSummary {
    pub target_node_id: i64,
    pub project_id: i64,
    pub target_path: String,
    pub target_kind: String,
    pub recoverable_bytes: RecoverableBytes,
    pub shared_count: u64,
    pub protected_count: u64,
    pub sensitive_count: u64,
    pub partial_footprint: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OperationPlanTarget {
    pub node_id: i64,
    pub project_id: i64,
    pub kind: String,
    pub path: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// One previewed entry of an Operation Plan. For large targets a single compact
/// `recursive_dir` item stands in for the whole subtree. Describes a potential
/// future action only — nothing is executed.
pub struct OperationPlanItem {
    pub node_id: Option<i64>,
    pub path: String,
    pub display_name: String,
    pub item_kind: String,
    pub action_label: String,
    pub risk: RiskTier,
    pub confidence: String,
    pub size_apparent: u64,
    pub physical_bytes: Option<u64>,
    pub hardlink_group: Option<String>,
    pub frees_space: bool,
    pub recursive_dir: bool,
    pub child_count: u64,
    pub partial: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SharedAssetRef {
    pub project_id: i64,
    pub project_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SharedAsset {
    pub node_id: i64,
    pub path: String,
    pub display_name: String,
    pub physical_bytes: Option<u64>,
    pub referenced_by: Vec<SharedAssetRef>,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DanglingAfter {
    pub referrer_node_id: i64,
    pub path: String,
    pub missing_path: String,
    pub confidence: String,
    /// The project the referrer lives in (None when it cannot be resolved).
    pub project_id: Option<i64>,
    /// Human-readable name of that project, for badging in the Risk Report.
    pub project_name: Option<String>,
    /// What kind of dependency would break: "workflow" for a workflow→model
    /// reference, or the relationship-issue kind for a local broken reference.
    pub dependency_kind: String,
    /// True when the referrer is in a DIFFERENT project than the one being
    /// removed — i.e. deleting this would break something the user may not be
    /// looking at. Cross-project dangling is the higher-risk case.
    pub cross_project: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SensitiveFileRef {
    pub node_id: Option<i64>,
    pub path: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedHit {
    pub node_id: Option<i64>,
    pub path: String,
    pub level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitWarning {
    pub project_id: i64,
    pub message: String,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConfidenceSummary {
    pub high: u64,
    pub medium: u64,
    pub low: u64,
    pub unknown: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// A **preview-only** plan of the future backup / quarantine-move / delete
/// actions for a target project or file. `read_only_preview` is always true and
/// no plan is persisted; it exists so the user can see impact and risk first.
pub struct OperationPlan {
    #[serde(default)]
    pub mutation_scope: MutationScope,
    pub plan_id: String,
    pub schema: String,
    pub created_at: String,
    pub target: OperationPlanTarget,
    pub action_label: String,
    pub items: Vec<OperationPlanItem>,
    pub recoverable_bytes: RecoverableBytes,
    pub shared_assets: Vec<SharedAsset>,
    pub dangling_after: Vec<DanglingAfter>,
    pub sensitive_files: Vec<SensitiveFileRef>,
    pub protected_hits: Vec<ProtectedHit>,
    pub git_warnings: Vec<GitWarning>,
    pub confidence_summary: ConfidenceSummary,
    pub recommended_action: String,
    pub read_only_preview: bool,
    pub plan_stale: bool,
    pub partial_footprint: bool,
    /// False means relationship indexes are still pending/failed somewhere;
    /// empty shared/dangling sections must not be interpreted as proof of none.
    pub relationship_evidence_complete: bool,
    /// True when the dangling-impact scan hit its per-query row cap, so more
    /// dependents than listed may exist.
    pub dangling_truncated: bool,
    pub external_services_unaffected: bool,
    pub target_fingerprint: String,
    /// The files counted in `recoverable_bytes.orphaned_on_removal`: in other
    /// projects, with this target as their only known link. At most
    /// [`ORPHANED_FILES_LISTED`]; each is cleaned from its own project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub orphaned_files: Vec<OrphanedFile>,
}

/// How many "files elsewhere that only this uses" a cleanup check lists by name.
pub const ORPHANED_FILES_LISTED: usize = 200;

/// A file in another project whose only known link is the checked target.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrphanedFile {
    pub node_id: i64,
    pub project_id: i64,
    /// Its path in its own project.
    pub path: String,
    pub display_name: String,
    pub bytes: u64,
}

/// Concrete file scope is distinct from a directory's measured footprint.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MutationScope {
    pub file_count: u64,
    pub file_bytes: u64,
    pub protected_file_count: u64,
    pub protected_file_bytes: u64,
    pub retained_count: u64,
    pub retained_paths: Vec<String>,
    /// Of `retained_count`: folders the scan keeps as one item (package, build
    /// and tool folders such as node_modules). Their size is measured but
    /// their files aren't listed, so nothing inside them is backed up or
    /// moved. A Review & clean delete lists them only when the person ticks
    /// them.
    #[serde(default)]
    pub unlisted_folder_count: u64,
    /// Those folders' project-relative paths (at most 20).
    #[serde(default)]
    pub unlisted_folder_paths: Vec<String>,
    /// Of `retained_count`: links (junctions, symbolic links), never followed,
    /// backed up, moved or deleted.
    #[serde(default)]
    pub link_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RiskTierCount {
    pub tier: RiskTier,
    pub count: u64,
    pub physical_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
/// Read-only risk projection of an [`OperationPlan`]: tier roll-ups, recoverable
/// bytes with caveats, and shared/dangling/sensitive/protected/git sections.
/// Describes potential future operations; runs none.
pub struct RiskReport {
    pub schema: String,
    pub generated_at: String,
    pub target: OperationPlanTarget,
    pub action_label: String,
    pub read_only_preview: bool,
    pub external_services_unaffected: bool,
    pub recoverable_bytes: RecoverableBytes,
    pub risk_counts: Vec<RiskTierCount>,
    pub shared_assets: Vec<SharedAsset>,
    pub dangling_after: Vec<DanglingAfter>,
    pub relationship_evidence_complete: bool,
    /// True when the dangling-impact scan hit its per-query row cap.
    pub dangling_truncated: bool,
    pub sensitive_files: Vec<SensitiveFileRef>,
    pub protected_hits: Vec<ProtectedHit>,
    pub git_warnings: Vec<GitWarning>,
    pub confidence_summary: ConfidenceSummary,
    pub recommended_action: String,
    pub caveats: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanPreviewStatus {
    pub job_id: String,
    pub state: String,
    pub target_node_id: i64,
    pub action_label: String,
    pub message: String,
    pub error: Option<String>,
    pub plan: Option<OperationPlan>,
    pub report: Option<RiskReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub path: String,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScannedFile {
    pub absolute_path: String,
    pub relative_path: String,
    pub display_path: String,
    pub display_name: String,
    pub item_kind: String,
    pub is_markdown: bool,
    pub is_context: bool,
    pub is_sensitive: bool,
    pub protected_level: Option<String>,
    pub child_count: i64,
    pub fully_scanned: bool,
    pub collapse_default: bool,
    pub scan_error: Option<String>,
    pub identity: Option<FileIdentity>,
    pub body: Option<String>,
    #[serde(default)]
    pub body_unchanged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScanOutcome {
    pub scanned_files: u64,
    pub indexed_documents: u64,
    pub inaccessible_items: u64,
    pub cancelled: bool,
    pub files: Vec<ScannedFile>,
    pub git: Option<GitRepoSummary>,
}

pub fn display_name_for_path(path: &str) -> String {
    path.replace('\\', "/")
        .rsplit('/')
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or(path)
        .to_string()
}

pub fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

pub fn display_path_for_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_native_question_can_be_open_at_a_time() {
        // Every part of the program that can put a Windows question on screen takes this slot, so
        // the test is about the one shared slot rather than about any caller: a second question is
        // refused while the first is up, and dropping the first lets the next one through.
        assert!(!NativeQuestionSlot::is_open());
        let first = NativeQuestionSlot::acquire().expect("the slot starts free");
        assert!(NativeQuestionSlot::is_open());
        assert_eq!(
            NativeQuestionSlot::acquire().err(),
            Some(NativeQuestionBusy)
        );
        drop(first);
        // Reading never takes the slot.
        assert!(!NativeQuestionSlot::is_open());
        assert!(!NativeQuestionSlot::is_open());
        let second = NativeQuestionSlot::acquire().expect("dropping the first released it");
        // A refusal must not consume the slot: the holder still has it.
        assert_eq!(
            NativeQuestionSlot::acquire().err(),
            Some(NativeQuestionBusy)
        );
        assert!(NativeQuestionSlot::is_open());
        drop(second);
        NativeQuestionSlot::acquire().expect("and again after the second");
        assert!(!NativeQuestionSlot::is_open());
    }

    #[test]
    fn a_test_run_is_recognised_and_the_owner_window_is_one_value() {
        assert!(native_questions_forbidden());
        // This test's own executable is one of Cargo's hashed test binaries.
        let exe = std::env::current_exe().expect("the test knows its executable");
        assert!(is_cargo_test_executable(&exe), "{}", exe.display());
        assert!(is_cargo_test_executable(std::path::Path::new(
            r"C:\x\target\debug\deps\code_hangar_desktop-0123456789abcdef.exe"
        )));
        for shipped in [
            r"C:\Program Files\Code Hangar\code-hangar-desktop.exe",
            r"C:\x\target\debug\code-hangar-desktop.exe",
            r"C:\x\deps\code-hangar-desktop.exe",
            r"C:\x\deps\app-0123456789abcdeg.exe",
        ] {
            assert!(!is_cargo_test_executable(std::path::Path::new(shipped)));
        }
        let before = native_question_owner();
        set_native_question_owner(0x1234);
        assert_eq!(native_question_owner(), 0x1234);
        set_native_question_owner(before);
    }

    #[test]
    fn git_remote_display_drops_credentials_queries_and_local_paths() {
        let token = format!("ghp_{}", "A".repeat(36));
        let credentialed = format!(
            "https://account:{token}@github.com/example/project.git?access_token={token}#private"
        );
        assert_eq!(
            redact_git_remote_url(&credentialed).as_deref(),
            Some("https://github.com/example/project.git")
        );
        assert_eq!(
            redact_git_remote_url("ssh://git@github.com/example/project.git").as_deref(),
            Some("ssh://github.com/example/project.git")
        );
        assert_eq!(
            redact_git_remote_url("git@github.com:example/project.git").as_deref(),
            Some("github.com:example/project.git")
        );
        assert_eq!(
            redact_git_remote_url(r"C:\Users\person\private.git").as_deref(),
            Some("[local path]")
        );
        assert_eq!(
            redact_git_remote_url(r"\\server\share\private.git").as_deref(),
            Some("[local path]")
        );
        assert_eq!(
            redact_git_remote_url("relative/client-private.git").as_deref(),
            Some("[local path]")
        );
        assert_eq!(
            redact_git_remote_url("github.com:example/project.git").as_deref(),
            Some("github.com:example/project.git")
        );
        assert_eq!(
            redact_git_remote_url("https://example.invalid/project.git?plain=value").as_deref(),
            Some("https://example.invalid/project.git")
        );
    }

    #[test]
    fn git_remote_display_omits_secret_shapes_outside_userinfo() {
        let token = format!("npm_{}", "B".repeat(36));
        let remote = format!("https://example.invalid/{token}/project.git");
        assert_eq!(
            redact_git_remote_url(&remote).as_deref(),
            Some("[remote omitted]")
        );
        assert_eq!(redact_git_remote_url("  "), None);
        assert_eq!(
            redact_git_remote_url("https://example.invalid/line\nbreak").as_deref(),
            Some("[remote omitted]")
        );
    }

    #[test]
    fn git_remote_display_rejects_helpers_encoding_and_invisible_controls() {
        let token = format!("ghp_{}", "C".repeat(36));
        let encoded_token = token
            .as_bytes()
            .iter()
            .map(|byte| format!("%{byte:02X}"))
            .collect::<String>();
        assert_eq!(
            redact_git_remote_url(r"ext::ssh -i C:\Users\NamedPerson\.ssh\id_rsa host").as_deref(),
            Some("[remote omitted]")
        );
        assert_eq!(
            redact_git_remote_url("helper://host/project.git").as_deref(),
            Some("[remote omitted]")
        );
        assert_eq!(
            redact_git_remote_url(&format!(
                "https://example.invalid/{encoded_token}/project.git"
            ))
            .as_deref(),
            Some("[remote omitted]")
        );
        assert_eq!(
            redact_git_remote_url("https://example.invalid/bad%2").as_deref(),
            Some("[remote omitted]")
        );
        assert_eq!(
            redact_git_remote_url("https://example.invalid/owner\u{202e}/project.git").as_deref(),
            Some("[remote omitted]")
        );
        for encoded_delimiter in ["%2F", "%3F", "%23", "%40", "%3A", "%25"] {
            let remote = format!("https://user:secret{encoded_delimiter}@evil.example/repo.git");
            assert_eq!(
                redact_git_remote_url(&remote).as_deref(),
                Some("[remote omitted]")
            );
        }
        assert_eq!(
            redact_git_remote_url("https://user:secret/evil.example/repo.git").as_deref(),
            Some("[remote omitted]")
        );
    }

    /// The app reads these names to tell "some conversations may be missing" from
    /// "only project folders may be missing", and a report saved before the two flags
    /// existed still loads, with both off.
    #[test]
    fn discovery_source_cut_off_flags_keep_their_names_and_default_off() {
        let hit = DiscoverySourceHit {
            scan_limited: true,
            conversations_may_be_missing: true,
            ran_out_of_time: true,
            source_kind: "codex_sessions".into(),
            source_label: "ChatGPT conversations".into(),
            path: r"C:\x".into(),
            exists: true,
            detail: None,
        };
        let json = serde_json::to_value(&hit).unwrap();
        assert_eq!(json["scanLimited"], true);
        assert_eq!(json["conversationsMayBeMissing"], true);
        assert_eq!(json["ranOutOfTime"], true);
        let older: DiscoverySourceHit = serde_json::from_value(serde_json::json!({
            "scanLimited": true,
            "sourceKind": "codex_sessions",
            "sourceLabel": "ChatGPT conversations",
            "path": "C:\\x",
            "exists": true,
            "detail": null
        }))
        .unwrap();
        assert!(older.scan_limited);
        assert!(!older.conversations_may_be_missing && !older.ran_out_of_time);
    }

    fn provider(mode: &str, base_url: &str, model: &str, format: &str) -> AiProviderConfig {
        AiProviderConfig {
            mode: mode.into(),
            base_url: base_url.into(),
            model: model.into(),
            format: format.into(),
        }
    }

    /// Product contract: each General AI option keeps its own settings; switching the
    /// active one (or turning General AI off) never loses another option's details.
    #[test]
    fn general_ai_options_keep_their_settings_side_by_side() {
        let local = provider(
            "local",
            "http://127.0.0.1:11434/v1",
            "qwen",
            "chat_completions",
        );
        let online = provider(
            "api",
            "https://api.openai.com/v1",
            "gpt-5.6",
            "chat_completions",
        );
        let codex = provider("codex", r"C:\Tools\codex.exe", "", "codex_oauth");
        let mut settings = GeneralAiSettings::from_single(&online);
        assert_eq!(settings.active_config(), online);
        assert!(settings.local.is_empty() && settings.codex.is_empty());
        settings.apply(&local);
        settings.apply(&codex);
        assert_eq!(settings.active_config(), codex);
        assert_eq!(settings.option("api").unwrap().base_url, online.base_url);
        assert_eq!(settings.option("local").unwrap().model, "qwen");
        // Off keeps every option's details and sends nowhere.
        settings.apply(&provider("off", "", "", "chat_completions"));
        let off = settings.active_config();
        assert_eq!((off.mode.as_str(), off.base_url.as_str()), ("off", ""));
        assert_eq!(settings.online.model, "gpt-5.6");
        assert_eq!(settings.codex.base_url, codex.base_url);
        // Back to the online service: exactly what was saved for it.
        settings.active = "api".into();
        assert_eq!(settings.active_config(), online);
        // A field the record doesn't know (a newer build's) is read past, and never written back:
        // a key field can never ride along.
        let json = serde_json::to_string(&settings).unwrap();
        assert!(
            json.contains("\"online\":{\"baseUrl\":\"https://api.openai.com/v1\""),
            "{json}"
        );
        assert_eq!(
            serde_json::from_str::<GeneralAiSettings>(&json).unwrap(),
            settings
        );
        let newer: GeneralAiSettings = serde_json::from_str(
            r#"{"active":"api","newer":1,"online":{"baseUrl":"https://x","apiKey":"leak"}}"#,
        )
        .unwrap();
        assert_eq!(newer.online.base_url, "https://x");
        assert!(!serde_json::to_string(&newer).unwrap().contains("leak"));
    }

    /// Locks the wire contract the frontend matches on: these two fields serialize
    /// as camelCase `isCurrent` and `app`, default to `false`/`null`, and round-trip.
    #[test]
    fn project_summary_serializes_is_current_and_app_camel_case() {
        let summary = ProjectSummary {
            id: 1,
            name: "ExampleProj".to_string(),
            path: r"D:\Example".to_string(),
            source: "registry".to_string(),
            context_count: 0,
            pinned: false,
            protected_level: None,
            scan_state: "scanned".to_string(),
            scan_root_id: None,
            antigravity_name: Some("ExampleProj".to_string()),
            is_current: true,
            app: Some("antigravity".to_string()),
            apps: vec!["antigravity".to_string(), "claude".to_string()],
        };
        let value = serde_json::to_value(&summary).unwrap();
        assert_eq!(value.get("isCurrent").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            value.get("app").and_then(|v| v.as_str()),
            Some("antigravity")
        );
        assert_eq!(
            value
                .get("apps")
                .and_then(|v| v.as_array())
                .map(|a| a.len()),
            Some(2)
        );
        // No snake_case leak.
        assert!(value.get("is_current").is_none());

        // Defaults: missing fields deserialize to false / None.
        let minimal = serde_json::json!({
            "id": 2, "name": "x", "path": "p", "source": "s",
            "contextCount": 0, "pinned": false, "protectedLevel": null,
            "scanState": "scanned", "scanRootId": null
        });
        let parsed: ProjectSummary = serde_json::from_value(minimal).unwrap();
        assert!(!parsed.is_current);
        assert_eq!(parsed.app, None);

        // Full round-trip is stable.
        let back: ProjectSummary = serde_json::from_value(value).unwrap();
        assert_eq!(back, summary);
    }

    /// Locks the Phase-6 full-hash confirmation wire contract: camelCase field
    /// names, sane defaults for the optional flags, and a stable round-trip.
    #[test]
    fn duplicate_confirmation_serializes_camel_case() {
        let confirmation = DuplicateConfirmation {
            target_node_id: 7,
            confirmed_groups: vec![ConfirmedDuplicateGroup {
                full_hash: "abc123".to_string(),
                size_bytes: 4096,
                member_count: 2,
                reclaimable_bytes: 4096,
                confidence: "High".to_string(),
                members: vec![DuplicateMember {
                    node_id: 7,
                    project_id: 1,
                    project_name: "demo".to_string(),
                    path: "copy-a.dat".to_string(),
                    display_name: "copy-a.dat".to_string(),
                    physical_bytes: Some(4096),
                    footprint_partial: false,
                }],
            }],
            checked_files: 3,
            bytes_hashed: 12288,
            reclaimable_bytes: 4096,
            partial: false,
        };
        let value = serde_json::to_value(&confirmation).unwrap();
        assert_eq!(value.get("targetNodeId").and_then(|v| v.as_i64()), Some(7));
        assert_eq!(value.get("checkedFiles").and_then(|v| v.as_u64()), Some(3));
        assert_eq!(
            value.get("bytesHashed").and_then(|v| v.as_u64()),
            Some(12288)
        );
        assert_eq!(
            value.get("reclaimableBytes").and_then(|v| v.as_u64()),
            Some(4096)
        );
        let group = value
            .get("confirmedGroups")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .unwrap();
        assert_eq!(
            group.get("fullHash").and_then(|v| v.as_str()),
            Some("abc123")
        );
        assert_eq!(
            group.get("confidence").and_then(|v| v.as_str()),
            Some("High")
        );
        // No snake_case leak.
        assert!(value.get("target_node_id").is_none());

        // Defaults: missing optional fields deserialize to their zero values.
        let minimal = serde_json::json!({ "targetNodeId": 9 });
        let parsed: DuplicateConfirmation = serde_json::from_value(minimal).unwrap();
        assert_eq!(parsed.target_node_id, 9);
        assert!(parsed.confirmed_groups.is_empty());
        assert_eq!(parsed.checked_files, 0);
        assert_eq!(parsed.bytes_hashed, 0);
        assert_eq!(parsed.reclaimable_bytes, 0);
        assert!(!parsed.partial);

        // Full round-trip is stable.
        let back: DuplicateConfirmation = serde_json::from_value(value).unwrap();
        assert_eq!(back, confirmation);
    }
}
