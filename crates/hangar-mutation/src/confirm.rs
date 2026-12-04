//! Session-local, cryptographically random confirmation grants.
//!
//! A grant is short-lived, single-use, and action-bound. Irreversible batch
//! actions additionally bind the exact server-generated preview digest,
//! topology groups, and target count. Nothing is persisted and a random-source
//! failure fails closed instead of falling back to time/PID/counters.
//!
//! Irreversible grants exist only scoped to a server-built preview:
//! `PermanentDelete` (Recovery) binds a [`ConfirmationBinding`], and the three
//! Review & clean delete kinds bind a [`ReviewDeleteBinding`]. The two binding
//! types never match each other, a grant of one kind never authorizes another,
//! and the action-only `issue`/`consume` pair refuses every irreversible kind.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::review_delete::{ReviewDeleteMode, REVIEW_DELETE_MAX_OBJECTS};

const DEFAULT_TTL: Duration = Duration::from_secs(5 * 60);
const DEFAULT_MAX_OUTSTANDING: usize = 128;
const TOKEN_BYTES: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAction {
    EnterMutationMode,
    /// Recovery's Delete permanently (archive-backed final removal).
    PermanentDelete,
    /// Review & clean: back up, then delete in place.
    DeleteAfterBackup,
    /// Review & clean: send to the Windows Recycle Bin.
    SendToRecycleBin,
    /// Review & clean: delete permanently with no copy of any kind.
    DeleteWithoutBackup,
}

impl ConfirmAction {
    /// Irreversible kinds. They are issued and consumed only against an exact
    /// server-built preview binding, never through the action-only methods.
    pub fn scoped_only(self) -> bool {
        matches!(
            self,
            ConfirmAction::PermanentDelete
                | ConfirmAction::DeleteAfterBackup
                | ConfirmAction::SendToRecycleBin
                | ConfirmAction::DeleteWithoutBackup
        )
    }

    /// The three Review & clean delete kinds, which bind a
    /// [`ReviewDeleteBinding`] instead of a [`ConfirmationBinding`].
    pub fn is_review_delete(self) -> bool {
        matches!(
            self,
            ConfirmAction::DeleteAfterBackup
                | ConfirmAction::SendToRecycleBin
                | ConfirmAction::DeleteWithoutBackup
        )
    }
}

/// Immutable binding for one Review & clean delete confirmation: the in-memory
/// preview id, its v2 digest, the delete mode and the exact number of files the
/// person was shown. Deliberately separate from [`ConfirmationBinding`], whose
/// count cap belongs to the elevated helper protocol; this one is bounded by
/// [`REVIEW_DELETE_MAX_OBJECTS`]. Fields are private so every binding passed
/// validation in [`ReviewDeleteBinding::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDeleteBinding {
    preview_id: String,
    preview_digest: String,
    mode: ReviewDeleteMode,
    count: u32,
}

impl ReviewDeleteBinding {
    pub fn new(
        preview_id: impl Into<String>,
        preview_digest: impl Into<String>,
        mode: ReviewDeleteMode,
        count: u32,
    ) -> Result<Self, ConfirmIssueError> {
        let binding = Self {
            preview_id: preview_id.into(),
            preview_digest: preview_digest.into(),
            mode,
            count,
        };
        binding.validate()?;
        Ok(binding)
    }

    fn validate(&self) -> Result<(), ConfirmIssueError> {
        if self.preview_id.is_empty() || self.preview_id.len() > 128 {
            return Err(ConfirmIssueError::InvalidBinding(
                "preview id must contain 1..=128 bytes".to_string(),
            ));
        }
        if !is_v2_digest(&self.preview_digest) {
            return Err(ConfirmIssueError::InvalidBinding(
                "preview digest must be exactly v2: followed by 64 lowercase hex characters"
                    .to_string(),
            ));
        }
        if self.count == 0 || self.count > REVIEW_DELETE_MAX_OBJECTS {
            return Err(ConfirmIssueError::InvalidBinding(format!(
                "a reviewed delete must name 1..={REVIEW_DELETE_MAX_OBJECTS} files"
            )));
        }
        Ok(())
    }

    pub fn preview_id(&self) -> &str {
        &self.preview_id
    }

    pub fn preview_digest(&self) -> &str {
        &self.preview_digest
    }

    pub fn mode(&self) -> ReviewDeleteMode {
        self.mode
    }

    pub fn count(&self) -> u32 {
        self.count
    }
}

/// Proof that one Review & clean delete grant was consumed for exactly this
/// binding. Only [`ConfirmTokenStore::consume_review_delete`] creates one; it is
/// neither `Clone` nor constructible elsewhere, so the delete executors can
/// demand it and a caller cannot reach them without spending a grant.
#[derive(Debug, PartialEq, Eq)]
pub struct ReviewDeleteAuthority {
    action: ConfirmAction,
    binding: ReviewDeleteBinding,
}

impl ReviewDeleteAuthority {
    pub fn action(&self) -> ConfirmAction {
        self.action
    }

    pub fn binding(&self) -> &ReviewDeleteBinding {
        &self.binding
    }
}

/// Immutable server-preview binding for an irreversible confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmationBinding {
    pub preview_id: String,
    pub preview_digest: String,
    pub topology_groups: Vec<String>,
    pub target_count: u32,
}

impl ConfirmationBinding {
    pub fn new(
        preview_id: impl Into<String>,
        preview_digest: impl Into<String>,
        topology_groups: impl IntoIterator<Item = String>,
        target_count: u32,
    ) -> Result<Self, ConfirmIssueError> {
        let preview_id = preview_id.into();
        let preview_digest = preview_digest.into();
        if preview_id.is_empty() || preview_id.len() > 128 {
            return Err(ConfirmIssueError::InvalidBinding(
                "preview id must contain 1..=128 bytes".to_string(),
            ));
        }
        if !is_v2_digest(&preview_digest) {
            return Err(ConfirmIssueError::InvalidBinding(
                "preview digest must be exactly v2: followed by 64 lowercase hex characters"
                    .to_string(),
            ));
        }
        if target_count == 0 {
            return Err(ConfirmIssueError::InvalidBinding(
                "an irreversible preview must contain at least one target".to_string(),
            ));
        }
        if target_count as usize > crate::MAX_CAPABILITIES_PER_INVOCATION {
            return Err(ConfirmIssueError::InvalidBinding(
                "confirmation target count exceeds the authenticated helper protocol bound"
                    .to_string(),
            ));
        }
        let mut topology_groups = topology_groups.into_iter().collect::<Vec<_>>();
        if topology_groups.is_empty()
            || topology_groups.len() > crate::MAX_CAPABILITIES_PER_INVOCATION
        {
            return Err(ConfirmIssueError::InvalidBinding(
                "topology groups exceed the one-elevation batch bound".to_string(),
            ));
        }
        if topology_groups
            .iter()
            .any(|group| group.is_empty() || group.len() > 256)
        {
            return Err(ConfirmIssueError::InvalidBinding(
                "topology group identifiers must contain 1..=256 bytes".to_string(),
            ));
        }
        topology_groups.sort_unstable();
        topology_groups.dedup();
        Ok(Self {
            preview_id,
            preview_digest,
            topology_groups,
            target_count,
        })
    }
}

#[derive(Debug, Error)]
pub enum ConfirmIssueError {
    #[error("confirmation random source failed: {0}")]
    Random(#[source] io::Error),
    #[error("too many outstanding confirmation grants")]
    Capacity,
    #[error("invalid confirmation binding: {0}")]
    InvalidBinding(String),
}

/// What a pending grant is bound to. The variants never compare equal to each
/// other, so a Recovery preview binding can't satisfy a Review & clean consume
/// and the reverse.
#[derive(Debug, Clone, PartialEq, Eq)]
enum GrantScope {
    ActionOnly,
    Preview(ConfirmationBinding),
    ReviewDelete(ReviewDeleteBinding),
}

#[derive(Debug, Clone)]
struct PendingConfirmation {
    action: ConfirmAction,
    scope: GrantScope,
    expires_at_tick: u64,
}

type TickSource = Arc<dyn Fn() -> u64 + Send + Sync>;
type RandomSource = Arc<dyn Fn(&mut [u8]) -> io::Result<()> + Send + Sync>;

pub struct ConfirmTokenStore {
    tokens: Mutex<HashMap<String, PendingConfirmation>>,
    ttl_millis: u64,
    max_outstanding: usize,
    tick_source: TickSource,
    random_source: RandomSource,
}

impl Default for ConfirmTokenStore {
    fn default() -> Self {
        Self {
            tokens: Mutex::new(HashMap::new()),
            ttl_millis: DEFAULT_TTL.as_millis() as u64,
            max_outstanding: DEFAULT_MAX_OUTSTANDING,
            tick_source: Arc::new(monotonic_millis),
            random_source: Arc::new(os_random),
        }
    }
}

impl ConfirmTokenStore {
    /// Issue a short-lived action-only grant. Irreversible kinds must use
    /// `issue_scoped` (Recovery) or `issue_review_delete` (Review & clean);
    /// action-only irreversible grants can be neither issued nor consumed.
    pub fn issue(&self, action: ConfirmAction) -> Result<String, ConfirmIssueError> {
        if action.scoped_only() {
            return Err(ConfirmIssueError::InvalidBinding(
                "permanent deletion requires an exact preview-scoped grant".to_string(),
            ));
        }
        self.issue_inner(action, GrantScope::ActionOnly)
    }

    pub fn issue_scoped(
        &self,
        action: ConfirmAction,
        binding: ConfirmationBinding,
    ) -> Result<String, ConfirmIssueError> {
        if action.is_review_delete() {
            return Err(ConfirmIssueError::InvalidBinding(
                "a Review & clean delete requires its own reviewed-delete binding".to_string(),
            ));
        }
        self.issue_inner(action, GrantScope::Preview(binding))
    }

    /// Issue a single-use grant for one Review & clean delete mode. The action
    /// must be the one that mode maps to, so a grant can never name one mode in
    /// its action and another in its binding.
    pub fn issue_review_delete(
        &self,
        action: ConfirmAction,
        binding: ReviewDeleteBinding,
    ) -> Result<String, ConfirmIssueError> {
        if !action.is_review_delete() || binding.mode.confirm_action() != action {
            return Err(ConfirmIssueError::InvalidBinding(
                "the confirmation kind doesn't match the reviewed delete mode".to_string(),
            ));
        }
        binding.validate()?;
        self.issue_inner(action, GrantScope::ReviewDelete(binding))
    }

    fn issue_inner(
        &self,
        action: ConfirmAction,
        scope: GrantScope,
    ) -> Result<String, ConfirmIssueError> {
        let now = (self.tick_source)();
        let mut tokens = self.tokens.lock().expect("confirm token mutex poisoned");
        tokens.retain(|_, pending| pending.expires_at_tick > now);
        if tokens.len() >= self.max_outstanding {
            return Err(ConfirmIssueError::Capacity);
        }
        for _ in 0..4 {
            let mut random = [0u8; TOKEN_BYTES];
            (self.random_source)(&mut random).map_err(ConfirmIssueError::Random)?;
            let token = hex(&random);
            if tokens.contains_key(&token) {
                continue;
            }
            tokens.insert(
                token.clone(),
                PendingConfirmation {
                    action,
                    scope,
                    expires_at_tick: now.saturating_add(self.ttl_millis),
                },
            );
            return Ok(token);
        }
        Err(ConfirmIssueError::Random(io::Error::other(
            "OS random source repeatedly returned an outstanding token",
        )))
    }

    /// Verify and consume an action-only grant. Irreversible grants are never
    /// accepted through this compatibility method.
    pub fn consume(&self, token: &str, action: ConfirmAction) -> bool {
        if action.scoped_only() {
            return false;
        }
        self.consume_inner(token, action, |scope| {
            matches!(scope, GrantScope::ActionOnly)
        })
    }

    pub fn consume_scoped(
        &self,
        token: &str,
        action: ConfirmAction,
        binding: &ConfirmationBinding,
    ) -> bool {
        if action.is_review_delete() {
            return false;
        }
        self.consume_inner(
            token,
            action,
            |scope| matches!(scope, GrantScope::Preview(pending) if pending == binding),
        )
    }

    /// Verify and consume a Review & clean delete grant for exactly this mode,
    /// preview, digest and count. Returns the authority the delete executors
    /// demand; any mismatch returns `None` and leaves the grant untouched.
    pub fn consume_review_delete(
        &self,
        token: &str,
        action: ConfirmAction,
        binding: &ReviewDeleteBinding,
    ) -> Option<ReviewDeleteAuthority> {
        if !action.is_review_delete()
            || binding.mode.confirm_action() != action
            || binding.validate().is_err()
        {
            return None;
        }
        self.consume_inner(
            token,
            action,
            |scope| matches!(scope, GrantScope::ReviewDelete(pending) if pending == binding),
        )
        .then(|| ReviewDeleteAuthority {
            action,
            binding: binding.clone(),
        })
    }

    fn consume_inner(
        &self,
        token: &str,
        action: ConfirmAction,
        scope_matches: impl Fn(&GrantScope) -> bool,
    ) -> bool {
        let now = (self.tick_source)();
        let mut tokens = self.tokens.lock().expect("confirm token mutex poisoned");
        tokens.retain(|_, pending| pending.expires_at_tick > now);
        let matches = tokens
            .get(token)
            .is_some_and(|pending| pending.action == action && scope_matches(&pending.scope));
        if matches {
            tokens.remove(token);
        }
        matches
    }

    #[cfg(test)]
    fn with_sources(
        ttl_millis: u64,
        max_outstanding: usize,
        tick_source: TickSource,
        random_source: RandomSource,
    ) -> Self {
        Self {
            tokens: Mutex::new(HashMap::new()),
            ttl_millis,
            max_outstanding,
            tick_source,
            random_source,
        }
    }
}

fn is_v2_digest(value: &str) -> bool {
    value.len() == 67
        && value.starts_with("v2:")
        && value[3..]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn monotonic_millis() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[cfg(windows)]
fn os_random(bytes: &mut [u8]) -> io::Result<()> {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };
    let size = u32::try_from(bytes.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "random request is too large"))?;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            size,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "BCryptGenRandom returned NTSTATUS 0x{:08x}",
            status as u32
        )))
    }
}

pub(crate) fn secure_random_hex_256() -> Result<String, ConfirmIssueError> {
    let mut random = [0u8; TOKEN_BYTES];
    os_random(&mut random).map_err(ConfirmIssueError::Random)?;
    Ok(hex(&random))
}

#[cfg(unix)]
fn os_random(bytes: &mut [u8]) -> io::Result<()> {
    use std::io::Read as _;
    std::fs::File::open("/dev/urandom")?.read_exact(bytes)
}

#[cfg(not(any(windows, unix)))]
fn os_random(_bytes: &mut [u8]) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no audited OS random source is available on this platform",
    ))
}

fn hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        write!(&mut output, "{byte:02x}").expect("String formatting cannot fail");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn binding(group: &str) -> ConfirmationBinding {
        ConfirmationBinding::new(
            "preview-1",
            format!("v2:{}", "ab".repeat(32)),
            [group.to_string()],
            2,
        )
        .unwrap()
    }

    #[test]
    fn token_is_single_use_and_action_bound() {
        let store = ConfirmTokenStore::default();
        let token = store.issue(ConfirmAction::EnterMutationMode).unwrap();
        assert!(!store.consume(&token, ConfirmAction::PermanentDelete));
        assert!(store.consume(&token, ConfirmAction::EnterMutationMode));
        assert!(!store.consume(&token, ConfirmAction::EnterMutationMode));
    }

    #[test]
    fn permanent_delete_requires_exact_preview_binding_and_is_single_use() {
        let store = ConfirmTokenStore::default();
        let expected = binding("project:7");
        let token = store
            .issue_scoped(ConfirmAction::PermanentDelete, expected.clone())
            .unwrap();
        assert!(!store.consume(&token, ConfirmAction::PermanentDelete));
        assert!(!store.consume_scoped(
            &token,
            ConfirmAction::PermanentDelete,
            &binding("project:8")
        ));
        assert!(store.consume_scoped(&token, ConfirmAction::PermanentDelete, &expected));
        assert!(!store.consume_scoped(&token, ConfirmAction::PermanentDelete, &expected));
    }

    #[test]
    fn expiry_and_capacity_cleanup_are_deterministic() {
        let tick = Arc::new(AtomicU64::new(10));
        let random_counter = Arc::new(AtomicU64::new(0));
        let store = ConfirmTokenStore::with_sources(
            5,
            1,
            {
                let tick = Arc::clone(&tick);
                Arc::new(move || tick.load(Ordering::SeqCst))
            },
            {
                let random_counter = Arc::clone(&random_counter);
                Arc::new(move |bytes| {
                    let value = random_counter.fetch_add(1, Ordering::SeqCst).to_le_bytes();
                    for (index, byte) in bytes.iter_mut().enumerate() {
                        *byte = value[index % value.len()];
                    }
                    Ok(())
                })
            },
        );
        let expired = store.issue(ConfirmAction::EnterMutationMode).unwrap();
        assert!(matches!(
            store.issue(ConfirmAction::EnterMutationMode),
            Err(ConfirmIssueError::Capacity)
        ));
        tick.store(16, Ordering::SeqCst);
        assert!(!store.consume(&expired, ConfirmAction::EnterMutationMode));
        assert!(store.issue(ConfirmAction::EnterMutationMode).is_ok());
    }

    #[test]
    fn random_source_failure_never_issues_a_predictable_fallback() {
        let store = ConfirmTokenStore::with_sources(
            100,
            1,
            Arc::new(|| 0),
            Arc::new(|_| Err(io::Error::other("synthetic RNG failure"))),
        );
        assert!(matches!(
            store.issue(ConfirmAction::EnterMutationMode),
            Err(ConfirmIssueError::Random(_))
        ));
        assert!(!store.consume("", ConfirmAction::EnterMutationMode));
    }

    #[test]
    fn binding_rejects_noncanonical_digest_and_empty_groups() {
        assert!(ConfirmationBinding::new("p", format!("v2:{}x", "ab".repeat(32)), [], 1).is_err());
        assert!(
            ConfirmationBinding::new("p", format!("v2:{}", "AB".repeat(32)), ["g".into()], 1)
                .is_err()
        );
    }

    const REVIEW_DELETE_ACTIONS: [ConfirmAction; 3] = [
        ConfirmAction::DeleteAfterBackup,
        ConfirmAction::SendToRecycleBin,
        ConfirmAction::DeleteWithoutBackup,
    ];

    fn mode_for(action: ConfirmAction) -> ReviewDeleteMode {
        match action {
            ConfirmAction::DeleteAfterBackup => ReviewDeleteMode::BackupThenDelete,
            ConfirmAction::SendToRecycleBin => ReviewDeleteMode::RecycleBin,
            ConfirmAction::DeleteWithoutBackup => ReviewDeleteMode::NoBackup,
            other => panic!("{other:?} is not a Review & clean delete kind"),
        }
    }

    fn review_binding(mode: ReviewDeleteMode, count: u32) -> ReviewDeleteBinding {
        ReviewDeleteBinding::new("preview-1", format!("v2:{}", "cd".repeat(32)), mode, count)
            .unwrap()
    }

    fn ticking_store(
        max_outstanding: usize,
        ttl_millis: u64,
    ) -> (ConfirmTokenStore, Arc<AtomicU64>) {
        let tick = Arc::new(AtomicU64::new(100));
        let random_counter = Arc::new(AtomicU64::new(1));
        let store = ConfirmTokenStore::with_sources(
            ttl_millis,
            max_outstanding,
            {
                let tick = Arc::clone(&tick);
                Arc::new(move || tick.load(Ordering::SeqCst))
            },
            Arc::new(move |bytes| {
                let value = random_counter.fetch_add(1, Ordering::SeqCst).to_le_bytes();
                for (index, byte) in bytes.iter_mut().enumerate() {
                    *byte = value[index % value.len()];
                }
                Ok(())
            }),
        );
        (store, tick)
    }

    #[test]
    fn delete_grants_are_scoped_only() {
        for action in [
            ConfirmAction::PermanentDelete,
            ConfirmAction::DeleteAfterBackup,
            ConfirmAction::SendToRecycleBin,
            ConfirmAction::DeleteWithoutBackup,
        ] {
            assert!(action.scoped_only(), "{action:?} must be scoped only");
            let store = ConfirmTokenStore::default();
            assert!(
                matches!(
                    store.issue(action),
                    Err(ConfirmIssueError::InvalidBinding(_))
                ),
                "{action:?} must never be issued action-only"
            );
            // An action-only grant of another kind can't be spent as this kind.
            let token = store.issue(ConfirmAction::EnterMutationMode).unwrap();
            assert!(!store.consume(&token, action));
            assert!(store.consume(&token, ConfirmAction::EnterMutationMode));
        }
        assert!(!ConfirmAction::EnterMutationMode.scoped_only());
        assert!(!ConfirmAction::EnterMutationMode.is_review_delete());
        assert!(!ConfirmAction::PermanentDelete.is_review_delete());

        // Even a real review-delete grant is never accepted by the action-only
        // consume, and the refused attempt doesn't spend it.
        let store = ConfirmTokenStore::default();
        for action in REVIEW_DELETE_ACTIONS {
            let binding = review_binding(mode_for(action), 3);
            let token = store.issue_review_delete(action, binding.clone()).unwrap();
            assert!(!store.consume(&token, action));
            assert!(store
                .consume_review_delete(&token, action, &binding)
                .is_some());
        }

        // A Review & clean kind can't ride on the Recovery binding type.
        let recovery_binding = binding("project:7");
        for action in REVIEW_DELETE_ACTIONS {
            assert!(store
                .issue_scoped(action, recovery_binding.clone())
                .is_err());
            assert!(!store.consume_scoped("anything", action, &recovery_binding));
        }
    }

    #[test]
    fn review_delete_grant_single_use_and_expires() {
        // The grant lives exactly as long as the preview it binds.
        assert_eq!(
            DEFAULT_TTL.as_secs(),
            crate::review_delete::REVIEW_DELETE_PREVIEW_TTL_SECONDS
        );
        let (store, tick) = ticking_store(2, 5 * 60 * 1000);
        let binding = review_binding(ReviewDeleteMode::NoBackup, 1_240);
        let token = store
            .issue_review_delete(ConfirmAction::DeleteWithoutBackup, binding.clone())
            .unwrap();
        assert_eq!(token.len(), TOKEN_BYTES * 2);
        let authority = store
            .consume_review_delete(&token, ConfirmAction::DeleteWithoutBackup, &binding)
            .expect("the first use is accepted");
        assert_eq!(authority.action(), ConfirmAction::DeleteWithoutBackup);
        assert_eq!(authority.binding(), &binding);
        assert!(store
            .consume_review_delete(&token, ConfirmAction::DeleteWithoutBackup, &binding)
            .is_none());

        // Expires after five minutes, and an expired grant is gone for good.
        let late = store
            .issue_review_delete(ConfirmAction::DeleteWithoutBackup, binding.clone())
            .unwrap();
        tick.fetch_add(5 * 60 * 1000, Ordering::SeqCst);
        assert!(store
            .consume_review_delete(&late, ConfirmAction::DeleteWithoutBackup, &binding)
            .is_none());
        tick.fetch_sub(1, Ordering::SeqCst);
        assert!(store
            .consume_review_delete(&late, ConfirmAction::DeleteWithoutBackup, &binding)
            .is_none());

        // Review-delete grants count against the shared outstanding limit.
        let (store, _tick) = ticking_store(1, 60_000);
        store
            .issue_scoped(ConfirmAction::PermanentDelete, binding_for_recovery())
            .unwrap();
        assert!(matches!(
            store.issue_review_delete(ConfirmAction::DeleteWithoutBackup, binding),
            Err(ConfirmIssueError::Capacity)
        ));
    }

    fn binding_for_recovery() -> ConfirmationBinding {
        binding("project:9")
    }

    #[test]
    fn grant_for_one_mode_cannot_authorize_another() {
        let store = ConfirmTokenStore::default();
        for issued in REVIEW_DELETE_ACTIONS {
            let issued_binding = review_binding(mode_for(issued), 12);
            // The action must be the one its binding's mode maps to.
            for other in REVIEW_DELETE_ACTIONS
                .into_iter()
                .filter(|other| *other != issued)
            {
                assert!(store
                    .issue_review_delete(other, issued_binding.clone())
                    .is_err());
            }
            let token = store
                .issue_review_delete(issued, issued_binding.clone())
                .unwrap();
            for other in REVIEW_DELETE_ACTIONS
                .into_iter()
                .filter(|other| *other != issued)
            {
                let other_binding = review_binding(mode_for(other), 12);
                assert!(store
                    .consume_review_delete(&token, other, &other_binding)
                    .is_none());
                // Same preview, digest and count, other action, own binding.
                assert!(store
                    .consume_review_delete(&token, other, &issued_binding)
                    .is_none());
            }
            // Another count, preview or digest for the same mode is refused too.
            let other_count = review_binding(mode_for(issued), 11);
            let other_preview = ReviewDeleteBinding::new(
                "preview-2",
                issued_binding.preview_digest(),
                mode_for(issued),
                12,
            )
            .unwrap();
            let other_digest = ReviewDeleteBinding::new(
                "preview-1",
                format!("v2:{}", "ef".repeat(32)),
                mode_for(issued),
                12,
            )
            .unwrap();
            for wrong in [&other_count, &other_preview, &other_digest] {
                assert!(store.consume_review_delete(&token, issued, wrong).is_none());
            }
            // None of the refusals spent the grant; the exact match spends it.
            assert!(store
                .consume_review_delete(&token, issued, &issued_binding)
                .is_some());
            assert!(store
                .consume_review_delete(&token, issued, &issued_binding)
                .is_none());
        }
    }

    #[test]
    fn permanent_delete_grant_cannot_authorize_review_delete_and_back() {
        let store = ConfirmTokenStore::default();
        let digest = format!("v2:{}", "ab".repeat(32));
        let recovery =
            ConfirmationBinding::new("preview-1", &digest, ["project:7".into()], 2).unwrap();
        let recovery_token = store
            .issue_scoped(ConfirmAction::PermanentDelete, recovery.clone())
            .unwrap();
        for action in REVIEW_DELETE_ACTIONS {
            // Same preview id, digest and count, so only the kind differs.
            let review =
                ReviewDeleteBinding::new("preview-1", &digest, mode_for(action), 2).unwrap();
            assert!(store
                .consume_review_delete(&recovery_token, action, &review)
                .is_none());

            let review_token = store.issue_review_delete(action, review.clone()).unwrap();
            assert!(!store.consume_scoped(
                &review_token,
                ConfirmAction::PermanentDelete,
                &recovery
            ));
            assert!(!store.consume(&review_token, ConfirmAction::PermanentDelete));
            assert!(store
                .consume_review_delete(&review_token, action, &review)
                .is_some());
        }
        assert!(store.consume_scoped(&recovery_token, ConfirmAction::PermanentDelete, &recovery));
    }

    #[test]
    fn count_zero_or_over_bound_refused() {
        let digest = format!("v2:{}", "ab".repeat(32));
        for mode in [
            ReviewDeleteMode::BackupThenDelete,
            ReviewDeleteMode::RecycleBin,
            ReviewDeleteMode::NoBackup,
        ] {
            assert!(ReviewDeleteBinding::new("p", &digest, mode, 0).is_err());
            assert!(
                ReviewDeleteBinding::new("p", &digest, mode, REVIEW_DELETE_MAX_OBJECTS + 1)
                    .is_err()
            );
            assert!(ReviewDeleteBinding::new("p", &digest, mode, u32::MAX).is_err());
            assert!(ReviewDeleteBinding::new("p", &digest, mode, 1).is_ok());
            assert!(
                ReviewDeleteBinding::new("p", &digest, mode, REVIEW_DELETE_MAX_OBJECTS).is_ok()
            );
        }
        // The bound is the reviewed-delete bound, not the helper protocol's: a
        // count the Recovery binding refuses is a valid reviewed delete.
        let beyond_helper = (crate::MAX_CAPABILITIES_PER_INVOCATION as u32) + 1;
        assert!(beyond_helper <= REVIEW_DELETE_MAX_OBJECTS);
        assert!(ConfirmationBinding::new("p", &digest, ["g".into()], beyond_helper).is_err());
        assert!(
            ReviewDeleteBinding::new("p", &digest, ReviewDeleteMode::NoBackup, beyond_helper)
                .is_ok()
        );
        // The preview id is bounded too.
        assert!(ReviewDeleteBinding::new("", &digest, ReviewDeleteMode::NoBackup, 1).is_err());
        assert!(
            ReviewDeleteBinding::new("x".repeat(129), &digest, ReviewDeleteMode::NoBackup, 1)
                .is_err()
        );
        assert!(
            ReviewDeleteBinding::new("x".repeat(128), &digest, ReviewDeleteMode::NoBackup, 1)
                .is_ok()
        );
    }

    #[test]
    fn digest_must_be_v2() {
        let hex = "ab".repeat(32);
        for bad in [
            hex.clone(),
            format!("v1:{hex}"),
            format!("V2:{hex}"),
            format!("v2:{}", "AB".repeat(32)),
            format!("v2:{}", &hex[..63]),
            format!("v2:{hex}0"),
            format!("v2:{}g", &hex[..63]),
            format!(" v2:{hex}"),
            String::new(),
        ] {
            assert!(
                ReviewDeleteBinding::new("p", &bad, ReviewDeleteMode::NoBackup, 1).is_err(),
                "{bad:?} must be refused"
            );
        }
        assert!(
            ReviewDeleteBinding::new("p", format!("v2:{hex}"), ReviewDeleteMode::NoBackup, 1)
                .is_ok()
        );
    }
}
