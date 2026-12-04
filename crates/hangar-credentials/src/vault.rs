//! The only code in Code Hangar that touches Windows Credential Manager.
//!
//! Test processes use a per-thread fake store. Production binaries use
//! Windows Credential Manager through `keyring`.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// The Credential Manager service Code Hangar's own keys are saved under.
pub const SERVICE: &str = "code-hangar";
const IMPORT_USER: &str = "code-hangar-import";
/// Set to `1` to make a spawned test program use the fake vault.
#[cfg(any(debug_assertions, test))]
pub const FAKE_VAULT_ENV: &str = "CODE_HANGAR_FAKE_VAULT";

/// Where a key lives in Credential Manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Name<'a> {
    Account(&'a str),
    Import(&'a str),
}

impl Name<'_> {
    fn fake_key(&self) -> &str {
        match self {
            Name::Account(name) | Name::Import(name) => name,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Name::Account(_) => "account",
            Name::Import(_) => "import",
        }
    }
}

struct OperationGuard {
    _process: MutexGuard<'static, ()>,
    #[cfg(windows)]
    _session: Option<SessionMutex>,
}

/// Keep every Code Hangar process in this Windows logon session out of the
/// Credential Manager compare/write/delete gap. Credential Manager has no
/// conditional update primitive, so the desktop and its local stdio sidecar
/// must share this named mutex as well as the in-process mutex.
fn operation_lock() -> Result<OperationGuard, String> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let process = LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    #[cfg(windows)]
    let session = if uses_fake_vault() {
        None
    } else {
        Some(SessionMutex::acquire()?)
    };
    Ok(OperationGuard {
        _process: process,
        #[cfg(windows)]
        _session: session,
    })
}

#[cfg(windows)]
struct SessionMutex(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl SessionMutex {
    const NAME: &'static str = "Local\\JCOMLabs.CodeHangar.CredentialVault.v1";

    fn acquire() -> Result<Self, String> {
        use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows_sys::Win32::System::Threading::{CreateMutexW, WaitForSingleObject, INFINITE};

        let name = Self::NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        // SAFETY: `name` is a live, NUL-terminated UTF-16 buffer; the returned
        // handle is owned by SessionMutex and closed in Drop.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(
                "Code Hangar could not lock Windows Credential Manager safely. Nothing was changed."
                    .to_string(),
            );
        }
        // SAFETY: `handle` is a valid mutex handle. An abandoned mutex means
        // its former owner exited and this thread now owns it.
        let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
        if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
            // SAFETY: the handle is valid and was not acquired.
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            return Err(
                "Code Hangar could not lock Windows Credential Manager safely. Nothing was changed."
                    .to_string(),
            );
        }
        Ok(Self(handle))
    }
}

#[cfg(windows)]
impl Drop for SessionMutex {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Threading::ReleaseMutex;
        // SAFETY: this guard owns the mutex until ReleaseMutex and owns the
        // kernel handle until CloseHandle.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// A secret read out of the vault. `Zeroizing` so the bytes are wiped from memory the moment the
/// value is dropped, instead of lingering until something else reuses that memory. Every read path
/// returns this, and callers keep it for as long as they hold the secret.
pub type Secret = zeroize::Zeroizing<String>;

fn read_checked_unlocked(name: Name<'_>) -> Result<Option<Secret>, String> {
    if uses_fake_vault() {
        #[cfg(test)]
        if fake::take_read_failure() {
            return Err("Could not read the key: injected fake-vault failure".to_string());
        }
        return Ok(fake::read(name.fake_key()).map(zeroize::Zeroizing::new));
    }
    match real::entry(name)?.get_password() {
        Ok(secret) => Ok(Some(zeroize::Zeroizing::new(secret))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(format!("Could not read the key: {err}")),
    }
}

fn read_unlocked(name: Name<'_>) -> Option<Secret> {
    read_checked_unlocked(name).ok().flatten()
}

fn write_unlocked(name: Name<'_>, secret: &str) -> Result<(), String> {
    if uses_fake_vault() {
        if fake::take_write_failure() {
            return Err("Could not save the key: injected fake-vault failure".to_string());
        }
        fake::put(name.fake_key(), secret);
        return Ok(());
    }
    real::entry(name)?
        .set_password(secret)
        .map_err(|err| format!("Could not save the key: {err}"))
}

fn delete_unlocked(name: Name<'_>) -> Result<(), String> {
    if uses_fake_vault() {
        if fake::take_delete_failure() {
            return Err("Could not remove the key: injected fake-vault failure".to_string());
        }
        fake::remove(name.fake_key());
        return Ok(());
    }
    match real::entry(name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(format!("Could not remove the key: {err}")),
    }
}

fn fingerprint_value(name: Name<'_>, secret: &str) -> String {
    let mut digest = blake3::Hasher::new();
    digest.update(b"code-hangar-credential-v1\0");
    for part in [
        name.kind().as_bytes(),
        name.fake_key().as_bytes(),
        secret.as_bytes(),
    ] {
        digest.update(&(part.len() as u64).to_le_bytes());
        digest.update(part);
    }
    digest.finalize().to_hex().to_string()
}

/// Whether this process uses the fake vault instead of Windows Credential Manager.
#[cfg(any(debug_assertions, test))]
fn fake_vault_runtime_opt_in_allowed(
    debug_build: bool,
    explicit_switch: Option<&str>,
    cargo_test_binary: bool,
) -> bool {
    debug_build && (explicit_switch.is_some_and(|value| value.trim() == "1") || cargo_test_binary)
}

#[cfg(feature = "test-process")]
static TEST_PROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Selected once by the linked test fixture, before libtest starts any thread.
#[doc(hidden)]
#[cfg(feature = "test-process")]
pub fn isolate_test_process() {
    TEST_PROCESS.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn uses_fake_vault() -> bool {
    #[cfg(feature = "test-process")]
    if TEST_PROCESS.load(std::sync::atomic::Ordering::SeqCst) {
        return true;
    }
    #[cfg(test)]
    {
        true
    }
    #[cfg(all(not(test), debug_assertions))]
    {
        static FAKE: OnceLock<bool> = OnceLock::new();
        *FAKE.get_or_init(|| {
            // Runtime opt-ins exist only for debug-built subprocess tests. Both
            // the environment switch and Cargo's hashed test-executable
            // recognition are compiled out of release binaries, so renaming a
            // production executable or changing its launch environment can never
            // divert credentials away from Windows Credential Manager.
            fake_vault_runtime_opt_in_allowed(
                true,
                std::env::var(FAKE_VAULT_ENV).ok().as_deref(),
                std::env::current_exe().is_ok_and(|exe| is_cargo_test_binary(&exe)),
            )
        })
    }
    #[cfg(all(not(test), not(debug_assertions)))]
    {
        false
    }
}

/// Recognise Cargo's hashed test executable shape without trusting a caller-controlled name.
pub fn is_cargo_test_binary(exe: &Path) -> bool {
    let in_deps = exe
        .parent()
        .and_then(Path::file_name)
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

/// Empty this thread's fake vault. Refuses to run against the real credential store.
pub fn fake_vault_reset() {
    assert!(
        uses_fake_vault(),
        "fake_vault_reset called outside a test process"
    );
    fake::clear();
}

/// Put a value in this thread's fake vault. Refuses to run against the real credential store.
pub fn fake_vault_put(name: &str, secret: &str) {
    assert!(
        uses_fake_vault(),
        "fake_vault_put called outside a test process"
    );
    fake::put(name, secret);
}

/// Make the next fake-vault write fail. Test processes only.
pub fn fake_vault_fail_next_write() {
    assert!(
        uses_fake_vault(),
        "fake_vault_fail_next_write called outside a test process"
    );
    fake::fail_next_write();
}

/// Make the next fake-vault delete fail. Test processes only.
pub fn fake_vault_fail_next_delete() {
    assert!(
        uses_fake_vault(),
        "fake_vault_fail_next_delete called outside a test process"
    );
    fake::fail_next_delete();
}

/// Read a saved key. `None` means absent or unreadable. The value wipes itself when dropped.
pub fn read(name: Name<'_>) -> Option<Secret> {
    let _guard = operation_lock().ok()?;
    read_unlocked(name)
}

/// Save a key. Errors never contain the key.
pub fn write(name: Name<'_>, secret: &str) -> Result<(), String> {
    let _guard = operation_lock()?;
    write_unlocked(name, secret)
}

/// Remove a saved key. Already absent counts as success.
pub fn delete(name: Name<'_>) -> Result<(), String> {
    let _guard = operation_lock()?;
    delete_unlocked(name)
}

/// A non-secret identity for the exact bytes currently stored in a fixed slot.
pub fn fingerprint(name: Name<'_>) -> Option<String> {
    let _guard = operation_lock().ok()?;
    read_unlocked(name).map(|secret| fingerprint_value(name, &secret))
}

/// Non-secret identities for several fixed slots, captured while renderer commands are excluded.
pub fn fingerprints(names: &[Name<'_>]) -> Vec<Option<String>> {
    fingerprints_checked(names).unwrap_or_else(|_| vec![None; names.len()])
}

/// Read all the identities, failing closed if even one slot cannot be queried.
pub fn fingerprints_checked(names: &[Name<'_>]) -> Result<Vec<Option<String>>, String> {
    Ok(review_credentials(names, |_| ())?.0)
}

fn checked_slots(names: &[Name<'_>]) -> Result<Vec<Option<Secret>>, String> {
    names.iter().copied().map(read_checked_unlocked).collect()
}

fn slot_fingerprints(names: &[Name<'_>], slots: &[Option<Secret>]) -> Vec<Option<String>> {
    names
        .iter()
        .zip(slots)
        .map(|(name, value)| value.as_ref().map(|value| fingerprint_value(*name, value)))
        .collect()
}

/// Build the non-secret description shown at confirmation from the same reads as its identities.
pub fn review_credentials<T>(
    names: &[Name<'_>],
    describe: impl FnOnce(&[Option<Secret>]) -> T,
) -> Result<(Vec<Option<String>>, T), String> {
    let _guard = operation_lock()?;
    let slots = checked_slots(names)?;
    Ok((slot_fingerprints(names, &slots), describe(&slots)))
}

/// Result of an identity-bound credential write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareWriteOutcome {
    /// At least one source/destination slot no longer held the bytes the
    /// caller reviewed. Nothing was written or deleted.
    Mismatch,
    /// The destination was written and read back exactly. `cleanup_complete`
    /// is false only when an old/import copy could not be removed afterwards.
    Written { cleanup_complete: bool },
}

/// Result of creating a credential in a slot that must still be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CreateIfAbsentOutcome {
    /// The slot already contained bytes. Nothing was changed.
    AlreadyExists,
    /// The secret was written and read back exactly. The fingerprint is public
    /// rollback identity; it cannot be used to recover the secret.
    Written { fingerprint: String },
}

/// Create one credential only while its fixed account is absent, verify the
/// exact readback, and return a non-secret identity under the same process and
/// Windows-session lock. This is used by desktop-to-CLI pairing so a renderer
/// can never overwrite an existing CLI profile or observe its access token.
pub fn create_if_absent_verified(
    name: Name<'_>,
    secret: &str,
) -> Result<CreateIfAbsentOutcome, String> {
    let _guard = operation_lock()?;
    if read_checked_unlocked(name)?.is_some() {
        return Ok(CreateIfAbsentOutcome::AlreadyExists);
    }
    write_unlocked(name, secret)?;
    match read_checked_unlocked(name)? {
        Some(verified) if verified.as_str() == secret => {
            Ok(CreateIfAbsentOutcome::Written {
                fingerprint: fingerprint_value(name, &verified),
            })
        }
        // Never delete by account after a failed readback: a concurrent actor
        // may already have replaced the bytes we wrote.
        _ => Err(
            "Windows Credential Manager did not read back the exact credential that was written. Code Hangar left the current account untouched because it could not bind cleanup to the exact bytes."
                .to_string(),
        ),
    }
}

/// Replace one credential only if the exact reviewed bytes are still present.
/// The returned fingerprint identifies only the newly written bytes, allowing
/// a later caller to roll back this write without deleting a concurrent value.
pub fn replace_if_fingerprint_verified(
    name: Name<'_>,
    expected: &str,
    secret: &str,
) -> Result<Option<String>, String> {
    let _guard = operation_lock()?;
    let Some(previous) = read_checked_unlocked(name)? else {
        return Ok(None);
    };
    if fingerprint_value(name, &previous) != expected {
        return Ok(None);
    }
    write_unlocked(name, secret)?;
    match read_checked_unlocked(name)? {
        Some(verified) if verified.as_str() == secret => {
            Ok(Some(fingerprint_value(name, &verified)))
        }
        // Never restore by account after a failed readback: a concurrent actor
        // may already have installed newer bytes.
        _ => Err(
            "Windows Credential Manager did not read back the exact replacement credential. Code Hangar left the current account untouched because it could not bind rollback to the exact bytes."
                .to_string(),
        ),
    }
}

/// Compare every relevant credential slot, write one destination, verify the
/// exact stored bytes, and then remove explicitly listed old/import copies
/// under one lock shared by every Code Hangar process in this Windows logon
/// session. This closes the check/write gap between the desktop, its renderer
/// commands and its local stdio sidecar without ever returning a secret.
pub fn compare_write_and_cleanup(
    checked_names: &[Name<'_>],
    expected: &[Option<String>],
    destination: Name<'_>,
    secret: &str,
    cleanup: &[Name<'_>],
) -> Result<CompareWriteOutcome, String> {
    compare_update_and_cleanup(checked_names, expected, destination, cleanup, |_| {
        Ok(Secret::new(secret.to_owned()))
    })
}

/// Construct the replacement from the same verified snapshot that authorized the write.
/// The callback must not call the vault: its slots are already held under the session lock.
pub fn compare_update_and_cleanup(
    checked_names: &[Name<'_>],
    expected: &[Option<String>],
    destination: Name<'_>,
    cleanup: &[Name<'_>],
    prepare: impl FnOnce(&[Option<Secret>]) -> Result<Secret, String>,
) -> Result<CompareWriteOutcome, String> {
    if checked_names.len() != expected.len()
        || !checked_names.contains(&destination)
        || cleanup
            .iter()
            .any(|name| *name == destination || !checked_names.contains(name))
    {
        return Err("The credential write plan is invalid. Nothing was changed.".to_string());
    }
    let _guard = operation_lock()?;
    let current = checked_slots(checked_names)?;
    if slot_fingerprints(checked_names, &current) != expected {
        return Ok(CompareWriteOutcome::Mismatch);
    }

    let secret = prepare(&current)?;
    write_unlocked(destination, &secret)?;
    match read_checked_unlocked(destination) {
        Ok(Some(verified)) if verified.as_str() == secret.as_str() => {}
        // An OS error or external replacement leaves us without an identity for rollback.
        // Keep the current destination and all cleanup slots until the person can review them.
        _ => return Err("The credential was written, but Windows Credential Manager could not verify it. Review the saved key before retrying. No credential was removed.".to_string()),
    }
    let mut cleanup_complete = true;
    for name in cleanup.iter().copied() {
        let index = checked_names
            .iter()
            .position(|checked| *checked == name)
            .expect("validated cleanup slot");
        if current[index].is_none() {
            continue;
        }
        if delete_unlocked(name).is_err() {
            cleanup_complete = false;
        }
    }
    Ok(CompareWriteOutcome::Written { cleanup_complete })
}

/// Delete one credential only when the exact bytes approved by the caller are still present.
/// Reads, compares and deletes under the same session-wide lock, so another Code Hangar process
/// cannot replace a key between the comparison and the removal.
pub fn delete_if_fingerprint(name: Name<'_>, expected: &str) -> Result<bool, String> {
    let _guard = operation_lock()?;
    let Some(secret) = read_checked_unlocked(name)? else {
        return Ok(false);
    };
    if fingerprint_value(name, &secret) != expected {
        return Ok(false);
    }
    delete_unlocked(name)?;
    Ok(true)
}

/// Delete a set of fixed slots only when all of their exact byte identities still match.
/// The compare and deletes share the same session-wide lock used by every vault read/write.
pub fn delete_all_if_fingerprints(
    names: &[Name<'_>],
    expected: &[Option<String>],
) -> Result<bool, String> {
    if names.len() != expected.len() {
        return Ok(false);
    }
    let _guard = operation_lock()?;
    let current = slot_fingerprints(names, &checked_slots(names)?);
    if current != expected {
        return Ok(false);
    }
    let total = current.iter().flatten().count();
    let present = names
        .iter()
        .copied()
        .zip(current)
        .filter_map(|(name, identity)| identity.map(|_| name));
    for (removed, name) in present.enumerate() {
        if let Err(error) = delete_unlocked(name) {
            return Err(if removed == 0 {
                error
            } else {
                format!("Windows removed {removed} of {total} saved credential records before the removal failed. Review the remaining saved keys before trying again. {error}")
            });
        }
    }
    Ok(true)
}

mod real {
    use super::{Name, IMPORT_USER, SERVICE};

    pub(super) fn entry(name: Name<'_>) -> Result<keyring::Entry, String> {
        assert!(
            !super::uses_fake_vault(),
            "a test tried to use the real Windows Credential Manager"
        );
        match name {
            Name::Account(account) => keyring::Entry::new(SERVICE, account),
            Name::Import(target) => keyring::Entry::new_with_target(target, IMPORT_USER, "key"),
        }
        .map_err(|err| format!("Windows Credential Manager error: {err}"))
    }
}

/// Per-thread stand-in used by tests, including tests in dependent crates.
#[doc(hidden)]
pub mod fake {
    use std::cell::RefCell;
    use std::collections::HashMap;

    thread_local! {
        static VAULT: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
        #[cfg(test)]
        static FAIL_READ_AFTER: RefCell<Option<usize>> = const { RefCell::new(None) };
        static FAIL_NEXT_WRITE: RefCell<bool> = const { RefCell::new(false) };
        static FAIL_DELETE_AFTER: RefCell<Option<usize>> = const { RefCell::new(None) };
    }

    pub fn put(name: &str, secret: &str) {
        assert!(
            super::uses_fake_vault(),
            "synthetic credentials require an isolated test process"
        );
        VAULT.with(|vault| vault.borrow_mut().insert(name.into(), secret.into()));
    }
    pub fn clear() {
        assert!(
            super::uses_fake_vault(),
            "synthetic credentials require an isolated test process"
        );
        VAULT.with(|vault| vault.borrow_mut().clear());
        #[cfg(test)]
        FAIL_READ_AFTER.with(|failure| *failure.borrow_mut() = None);
        FAIL_NEXT_WRITE.with(|failure| *failure.borrow_mut() = false);
        FAIL_DELETE_AFTER.with(|failure| *failure.borrow_mut() = None);
    }
    pub fn read(name: &str) -> Option<String> {
        VAULT.with(|vault| vault.borrow().get(name).cloned())
    }
    pub fn remove(name: &str) -> bool {
        VAULT.with(|vault| vault.borrow_mut().remove(name).is_some())
    }
    #[cfg(test)]
    pub(crate) fn fail_read_after(successful_reads: usize) {
        FAIL_READ_AFTER.with(|failure| *failure.borrow_mut() = Some(successful_reads));
    }
    #[cfg(test)]
    pub(super) fn take_read_failure() -> bool {
        FAIL_READ_AFTER.with(take_failure_after)
    }
    fn take_failure_after(failure: &RefCell<Option<usize>>) -> bool {
        let mut remaining = failure.borrow_mut();
        match *remaining {
            None => false,
            Some(0) => {
                *remaining = None;
                true
            }
            Some(count) => {
                *remaining = Some(count - 1);
                false
            }
        }
    }
    pub fn fail_next_write() {
        FAIL_NEXT_WRITE.with(|failure| *failure.borrow_mut() = true);
    }
    pub fn fail_next_delete() {
        fail_delete_after(0);
    }
    pub(super) fn fail_delete_after(successful_deletes: usize) {
        FAIL_DELETE_AFTER.with(|failure| *failure.borrow_mut() = Some(successful_deletes));
    }
    pub fn take_write_failure() -> bool {
        FAIL_NEXT_WRITE.with(|failure| std::mem::take(&mut *failure.borrow_mut()))
    }
    pub fn take_delete_failure() -> bool {
        FAIL_DELETE_AFTER.with(take_failure_after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn unreadable_is_never_treated_as_absent_for_a_write_or_delete() {
        fake_vault_reset();
        let first = Name::Account("synthetic-primary");
        let second = Name::Account("synthetic-secondary");
        write(first, "first-fixture").unwrap();
        write(second, "second-fixture").unwrap();
        let names = [first, second];
        let original = fingerprints_checked(&names).unwrap();
        let expected_missing = [None, original[1].clone()];

        fake::fail_read_after(0);
        assert!(compare_write_and_cleanup(
            &names,
            &expected_missing,
            first,
            "new-fixture",
            &[second]
        )
        .is_err());
        assert_eq!(fingerprints_checked(&names).unwrap(), original);
        fake::fail_read_after(0);
        assert!(delete_all_if_fingerprints(&names, &expected_missing).is_err());
        assert_eq!(fingerprints_checked(&names).unwrap(), original);
    }

    #[test]
    fn partial_delete_reports_progress_and_preserves_the_second_credential_for_retry() {
        fake_vault_reset();
        let current = Name::Account("synthetic-current");
        let legacy = Name::Account("synthetic-legacy");
        write(current, "first-fixture").unwrap();
        write(legacy, "second-fixture").unwrap();
        let names = [current, legacy];
        let approved = fingerprints_checked(&names).unwrap();

        fake::fail_delete_after(1);
        let error = delete_all_if_fingerprints(&names, &approved).unwrap_err();
        assert!(error.contains("Windows removed 1 of 2 saved credential records"));
        assert!(error.contains("Review the remaining saved keys"));
        let remaining = fingerprints_checked(&names).unwrap();
        assert!(remaining[0].is_none());
        assert_eq!(remaining[1], approved[1]);
        assert!(!delete_all_if_fingerprints(&names, &approved).unwrap());
        assert!(delete_all_if_fingerprints(&names, &remaining).unwrap());
        assert!(fingerprints_checked(&names)
            .unwrap()
            .iter()
            .all(Option::is_none));
    }

    #[test]
    fn failed_verification_preserves_the_written_slot_and_every_cleanup_slot() {
        fake_vault_reset();
        let destination = Name::Account("synthetic-destination");
        let legacy = Name::Account("synthetic-legacy");
        write(legacy, "retained-fixture").unwrap();
        let names = [destination, legacy];
        let before = fingerprints_checked(&names).unwrap();
        fake::fail_read_after(names.len());
        let message =
            compare_write_and_cleanup(&names, &before, destination, "new-fixture", &[legacy])
                .unwrap_err();
        assert!(message.contains("could not verify"));
        assert!(!message.contains("new-fixture"));
        let after = fingerprints_checked(&names).unwrap();
        assert!(after[0].is_some());
        assert_eq!(after[1], before[1]);
    }

    #[test]
    fn tests_use_the_fake_vault() {
        assert!(uses_fake_vault());
        fake_vault_reset();
        write(Name::Account("ai-provider-api-key"), "synthetic-key-0001").unwrap();
        assert_eq!(
            read(Name::Account("ai-provider-api-key"))
                .as_ref()
                .map(|key| key.as_str()),
            Some("synthetic-key-0001")
        );
        delete(Name::Account("ai-provider-api-key")).unwrap();
        assert_eq!(read(Name::Account("ai-provider-api-key")), None);
    }

    #[test]
    fn production_policy_never_allows_a_runtime_fake_vault_opt_in() {
        assert!(!fake_vault_runtime_opt_in_allowed(false, Some("1"), false));
        assert!(!fake_vault_runtime_opt_in_allowed(false, Some(" 1 "), true));
        assert!(!fake_vault_runtime_opt_in_allowed(false, None, true));
        assert!(fake_vault_runtime_opt_in_allowed(true, Some("1"), false));
        assert!(fake_vault_runtime_opt_in_allowed(true, None, true));
        assert!(!fake_vault_runtime_opt_in_allowed(true, Some("0"), false));
    }

    #[test]
    fn create_if_absent_never_overwrites_and_returns_exact_rollback_identity() {
        fake_vault_reset();
        let slot = Name::Account("automation-cli/v1/default");
        let outcome = create_if_absent_verified(slot, "synthetic-cli-token-1").unwrap();
        let CreateIfAbsentOutcome::Written {
            fingerprint: written_fingerprint,
        } = outcome
        else {
            panic!("an empty slot was not created");
        };
        assert_eq!(
            fingerprint(slot).as_deref(),
            Some(written_fingerprint.as_str())
        );
        assert_eq!(
            create_if_absent_verified(slot, "replacement-must-not-win").unwrap(),
            CreateIfAbsentOutcome::AlreadyExists
        );
        assert_eq!(
            read(slot).as_deref().map(String::as_str),
            Some("synthetic-cli-token-1")
        );
        assert!(delete_if_fingerprint(slot, &written_fingerprint).unwrap());
        assert_eq!(read(slot), None);
    }

    #[test]
    fn replacement_and_cleanup_are_both_bound_to_exact_fingerprints() {
        fake_vault_reset();
        let slot = Name::Account("automation-cli/v1/codex");
        write(slot, "old-token").unwrap();
        let old = fingerprint(slot).unwrap();
        assert_eq!(
            replace_if_fingerprint_verified(slot, "wrong-fingerprint", "new-token").unwrap(),
            None
        );
        assert_eq!(
            read(slot).as_ref().map(|value| value.as_str()),
            Some("old-token")
        );

        let new = replace_if_fingerprint_verified(slot, &old, "new-token")
            .unwrap()
            .unwrap();
        assert_eq!(fingerprint(slot).as_deref(), Some(new.as_str()));
        write(slot, "concurrent-token").unwrap();
        assert!(!delete_if_fingerprint(slot, &new).unwrap());
        assert_eq!(
            read(slot).as_ref().map(|value| value.as_str()),
            Some("concurrent-token")
        );
    }

    #[test]
    fn only_hashed_cargo_test_programs_are_recognised() {
        assert!(is_cargo_test_binary(&PathBuf::from(
            "C:/Work/CodeHangar/target/debug/deps/hangar_api-0123456789abcdef.exe"
        )));
        assert!(!is_cargo_test_binary(&PathBuf::from(
            r"C:\Program Files\Code Hangar\code-hangar-desktop.exe"
        )));
    }

    #[test]
    fn exact_delete_refuses_a_replaced_credential() {
        fake_vault_reset();
        let name = Name::Account("ai-provider-api-key");
        write(name, "synthetic-key-0001").unwrap();
        let approved = fingerprint(name).unwrap();
        write(name, "synthetic-key-0002").unwrap();
        assert!(!delete_if_fingerprint(name, &approved).unwrap());
        assert_eq!(
            read(name).as_ref().map(|key| key.as_str()),
            Some("synthetic-key-0002")
        );
        let current = fingerprint(name).unwrap();
        assert!(delete_if_fingerprint(name, &current).unwrap());
        assert_eq!(read(name), None);
    }

    #[test]
    fn compared_write_refuses_stale_slots_and_cleans_only_after_verified_write() {
        fake_vault_reset();
        let waiting = Name::Import("code-hangar-import/general-ai");
        let destination = Name::Account("ai-provider-api-key");
        let legacy = Name::Account("anthropic-api-key");
        write(waiting, "synthetic-waiting-key-0001").unwrap();
        write(destination, "old-origin\nsynthetic-old-key-0001").unwrap();
        write(legacy, "synthetic-legacy-key-0001").unwrap();
        let names = [waiting, destination, legacy];
        let approved = fingerprints(&names);

        write(destination, "raced-origin\nsynthetic-raced-key-0001").unwrap();
        assert_eq!(
            compare_write_and_cleanup(
                &names,
                &approved,
                destination,
                "new-origin\nsynthetic-new-key-0001",
                &[waiting, legacy],
            )
            .unwrap(),
            CompareWriteOutcome::Mismatch
        );
        assert_eq!(
            read(destination).as_ref().map(|key| key.as_str()),
            Some("raced-origin\nsynthetic-raced-key-0001")
        );
        assert!(read(waiting).is_some());
        assert!(read(legacy).is_some());

        let current = fingerprints(&names);
        assert_eq!(
            compare_write_and_cleanup(
                &names,
                &current,
                destination,
                "new-origin\nsynthetic-new-key-0001",
                &[waiting, legacy],
            )
            .unwrap(),
            CompareWriteOutcome::Written {
                cleanup_complete: true
            }
        );
        assert_eq!(
            read(destination).as_ref().map(|key| key.as_str()),
            Some("new-origin\nsynthetic-new-key-0001")
        );
        assert_eq!(read(waiting), None);
        assert_eq!(read(legacy), None);
    }

    #[test]
    fn a_read_secret_wipes_itself_when_it_is_dropped() {
        // The vault used to hand out a plain String, so a key stayed in memory until something else
        // reused it. Every read now returns a value that wipes its own bytes, and the type is what
        // keeps that true: this fails to compile if a read ever goes back to a bare String.
        fake_vault_reset();
        write(Name::Account("ai-provider-api-key"), "synthetic-wipe-0001").unwrap();

        let secret: Secret = read(Name::Account("ai-provider-api-key")).expect("the key is stored");
        assert_eq!(secret.as_str(), "synthetic-wipe-0001");
        // The value still carries the key while it is held.
        let held = secret.clone();
        drop(secret);
        assert_eq!(held.as_str(), "synthetic-wipe-0001");
        drop(held);
        fake_vault_reset();
    }

    #[cfg(windows)]
    #[test]
    fn named_session_mutex_excludes_another_thread() {
        use std::sync::mpsc;
        use std::time::Duration;

        let first = SessionMutex::acquire().unwrap();
        let (started_tx, started_rx) = mpsc::channel();
        let (acquired_tx, acquired_rx) = mpsc::channel();
        let waiter = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            let _second = SessionMutex::acquire().unwrap();
            acquired_tx.send(()).unwrap();
        });

        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(acquired_rx
            .recv_timeout(Duration::from_millis(100))
            .is_err());
        drop(first);
        acquired_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        waiter.join().unwrap();
    }
}
