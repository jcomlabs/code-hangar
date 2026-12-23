//! Native-process authority for renderer-requested destructive actions.
//!
//! The webview may ask for an action, but it never supplies authority for it.
//! A grant is created only after the Windows confirmation returns an explicit
//! Yes, is bound to the canonical operation facts, expires quickly, and is
//! removed before it is checked so a mismatch cannot be retried or replayed.

use std::collections::HashMap;
#[cfg(not(windows))]
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GRANT_TTL: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeActionBinding {
    operation: String,
    canonical_facts: String,
}

impl NativeActionBinding {
    pub fn new(operation: &str, canonical_facts: String) -> Result<Self, String> {
        if operation.is_empty() || canonical_facts.is_empty() {
            return Err(
                "The native confirmation facts were incomplete. Nothing was changed.".to_string(),
            );
        }
        Ok(Self {
            operation: operation.to_string(),
            canonical_facts,
        })
    }
}

#[derive(Debug)]
struct NativeGrant {
    binding: NativeActionBinding,
    issued_at: Instant,
}

#[derive(Clone, Debug, Default)]
pub struct NativeActionGrants {
    grants: Arc<Mutex<HashMap<String, NativeGrant>>>,
}

impl NativeActionGrants {
    /// Issue authority only from native code after an explicit native Yes.
    pub fn issue(&self, binding: NativeActionBinding) -> Result<String, String> {
        let mut grants = self
            .grants
            .lock()
            .map_err(|_| "Native confirmation state is unavailable. Nothing was changed.")?;
        let now = Instant::now();
        grants.retain(|_, grant| now.duration_since(grant.issued_at) <= GRANT_TTL);
        for _ in 0..4 {
            let token = random_token()?;
            if !grants.contains_key(&token) {
                grants.insert(
                    token.clone(),
                    NativeGrant {
                        binding,
                        issued_at: now,
                    },
                );
                return Ok(token);
            }
        }
        Err(
            "Windows could not create a unique native confirmation. Nothing was changed."
                .to_string(),
        )
    }

    /// Consume before checking. A wrong payload, expired token, or replay gets
    /// no second chance and therefore cannot be used as a binding oracle.
    pub fn consume(&self, token: &str, expected: &NativeActionBinding) -> Result<(), String> {
        let grant = self
            .grants
            .lock()
            .map_err(|_| "Native confirmation state is unavailable. Nothing was changed.")?
            .remove(token)
            .ok_or_else(|| {
                "This action has no fresh native confirmation. Nothing was changed.".to_string()
            })?;
        if grant.issued_at.elapsed() > GRANT_TTL || &grant.binding != expected {
            return Err(
                "The action no longer matches its Windows question. Nothing was changed."
                    .to_string(),
            );
        }
        Ok(())
    }

    /// Take a fresh grant now and check its binding later, for actions whose
    /// re-read after Yes can take longer than the grant lives (re-hashing every
    /// file of a large backup). The grant is gone after this call either way.
    #[cfg(any(feature = "mutation", test))]
    pub fn take_fresh(&self, token: &str) -> Result<NativeActionBinding, String> {
        let grant = self
            .grants
            .lock()
            .map_err(|_| "Native confirmation state is unavailable. Nothing was changed.")?
            .remove(token)
            .ok_or_else(|| {
                "This action has no fresh native confirmation. Nothing was changed.".to_string()
            })?;
        if grant.issued_at.elapsed() > GRANT_TTL {
            return Err(
                "The action no longer matches its Windows question. Nothing was changed."
                    .to_string(),
            );
        }
        Ok(grant.binding)
    }

    #[cfg(test)]
    fn issue_at(&self, token: &str, binding: NativeActionBinding, issued_at: Instant) {
        self.grants
            .lock()
            .unwrap()
            .insert(token.to_string(), NativeGrant { binding, issued_at });
    }
}

pub(crate) fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    fill_random(&mut bytes)?;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        token.push(HEX[(byte >> 4) as usize] as char);
        token.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(token)
}

#[cfg(windows)]
fn fill_random(bytes: &mut [u8]) -> Result<(), String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };

    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status < 0 {
        return Err(
            "Windows could not create native confirmation authority. Nothing was changed."
                .to_string(),
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn fill_random(bytes: &mut [u8]) -> Result<(), String> {
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(bytes))
        .map_err(|_| {
            "The operating system could not create native confirmation authority. Nothing was changed."
                .to_string()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(operation: &str, facts: &str) -> NativeActionBinding {
        NativeActionBinding::new(operation, facts.to_string()).unwrap()
    }

    #[test]
    fn grant_is_single_use_and_exactly_bound() {
        let grants = NativeActionGrants::default();
        let exact = binding("comment_delete", r#"{"commentId":7,"body":"before"}"#);
        let token = grants.issue(exact.clone()).unwrap();
        grants.consume(&token, &exact).unwrap();
        assert!(grants.consume(&token, &exact).is_err());
    }

    #[test]
    fn mismatched_payload_burns_the_grant() {
        let grants = NativeActionGrants::default();
        let exact = binding("comment_edit", r#"{"commentId":7,"body":"after"}"#);
        let changed = binding("comment_edit", r#"{"commentId":8,"body":"after"}"#);
        let token = grants.issue(exact.clone()).unwrap();
        assert!(grants.consume(&token, &changed).is_err());
        assert!(grants.consume(&token, &exact).is_err());
    }

    #[test]
    fn operation_name_is_part_of_the_binding() {
        let grants = NativeActionGrants::default();
        let delete = binding("kept_note_delete", r#"{"kind":"comment","id":2}"#);
        let edit = binding("comment_edit", r#"{"kind":"comment","id":2}"#);
        let token = grants.issue(delete).unwrap();
        assert!(grants.consume(&token, &edit).is_err());
    }

    #[test]
    fn a_taken_grant_is_single_use_and_carries_its_binding() {
        let grants = NativeActionGrants::default();
        let exact = binding("mutation_backup_start", r#"{"files":5}"#);
        let token = grants.issue(exact.clone()).unwrap();
        assert_eq!(grants.take_fresh(&token).unwrap(), exact);
        assert!(grants.take_fresh(&token).is_err());
        // An Instant can't go back before the PC started: just after a restart there is
        // no "older than the grant's life" to build, so that one check waits for a later run.
        let Some(old) = Instant::now().checked_sub(GRANT_TTL + Duration::from_secs(1)) else {
            eprintln!("skipped the expiry check: the PC started less than {GRANT_TTL:?} ago");
            return;
        };
        grants.issue_at("old", exact, old);
        assert!(grants.take_fresh("old").is_err());
    }

    #[test]
    fn expired_grant_is_refused_and_removed() {
        let grants = NativeActionGrants::default();
        let exact = binding("reset_all_projects", r#"{"keepRecovery":false}"#);
        let Some(old) = Instant::now().checked_sub(GRANT_TTL + Duration::from_secs(1)) else {
            eprintln!("skipped: the PC started less than {GRANT_TTL:?} ago");
            return;
        };
        grants.issue_at("expired", exact.clone(), old);
        assert!(grants.consume("expired", &exact).is_err());
        assert!(grants.consume("expired", &exact).is_err());
    }
}
