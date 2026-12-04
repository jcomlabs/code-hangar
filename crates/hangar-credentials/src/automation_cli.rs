//! Credential Manager names for the local automation CLI.
//!
//! Production deliberately keeps the original account name. Isolated QA
//! builds receive a namespace derived from the exact Tauri application
//! identifier that also owns their session descriptor. No environment or
//! filesystem value participates in this mapping at runtime.

pub const CREDENTIAL_BINDING_SCHEMA: &str = "codehangar/cli-credential-binding/1";
pub const PRODUCTION_APP_IDENTIFIER: &str = "local.codehangar.desktop";
pub const PRODUCTION_ACCOUNT_PREFIX: &str = "automation-cli/v1/";
const QA_APP_IDENTIFIER_PREFIX: &str = "local.codehangar.qa-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutomationCliCredentialBinding {
    app_identifier: String,
    account_prefix: String,
    mode: &'static str,
}

impl AutomationCliCredentialBinding {
    pub fn app_identifier(&self) -> &str {
        &self.app_identifier
    }

    pub fn account_prefix(&self) -> &str {
        &self.account_prefix
    }

    pub fn mode(&self) -> &'static str {
        self.mode
    }

    pub fn account(&self, profile: &str) -> String {
        format!("{}{profile}", self.account_prefix)
    }
}

/// Resolve the only two supported credential namespaces.
///
/// The production mapping is preserved byte for byte. QA identifiers are
/// intentionally narrow and become part of an isolated account prefix.
pub fn automation_cli_credential_binding(
    app_identifier: &str,
) -> Result<AutomationCliCredentialBinding, String> {
    if app_identifier == PRODUCTION_APP_IDENTIFIER {
        return Ok(AutomationCliCredentialBinding {
            app_identifier: app_identifier.to_string(),
            account_prefix: PRODUCTION_ACCOUNT_PREFIX.to_string(),
            mode: "production-fixed",
        });
    }
    if !valid_qa_app_identifier(app_identifier) {
        return Err(
            "The automation CLI credential namespace is not a trusted production or isolated QA identifier."
                .to_string(),
        );
    }
    Ok(AutomationCliCredentialBinding {
        app_identifier: app_identifier.to_string(),
        account_prefix: format!("{PRODUCTION_ACCOUNT_PREFIX}qa/{app_identifier}/"),
        mode: "qa-identifier",
    })
}

pub fn valid_qa_app_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    let prefix = QA_APP_IDENTIFIER_PREFIX.as_bytes();
    if bytes.len() <= prefix.len() || bytes.len() > 128 || !bytes.starts_with(prefix) {
        return false;
    }
    let suffix = &bytes[prefix.len()..];
    if !suffix
        .first()
        .is_some_and(|byte| ascii_lower_or_digit(*byte))
        || !suffix
            .last()
            .is_some_and(|byte| ascii_lower_or_digit(*byte))
    {
        return false;
    }
    let mut previous_dot = false;
    for byte in suffix {
        if !(ascii_lower_or_digit(*byte) || *byte == b'.' || *byte == b'-') {
            return false;
        }
        if *byte == b'.' && previous_dot {
            return false;
        }
        previous_dot = *byte == b'.';
    }
    true
}

fn ascii_lower_or_digit(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{
        create_if_absent_verified, delete_if_fingerprint, fake_vault_reset, fingerprint, read,
        replace_if_fingerprint_verified, CreateIfAbsentOutcome, Name,
    };

    #[test]
    fn production_account_name_is_preserved_exactly() {
        let binding = automation_cli_credential_binding(PRODUCTION_APP_IDENTIFIER).unwrap();
        assert_eq!(binding.mode(), "production-fixed");
        assert_eq!(binding.account_prefix(), "automation-cli/v1/");
        assert_eq!(binding.account("qa-cli"), "automation-cli/v1/qa-cli");
    }

    #[test]
    fn qa_identifiers_receive_distinct_fail_closed_namespaces() {
        let first = automation_cli_credential_binding("local.codehangar.qa-owner-a").unwrap();
        let second = automation_cli_credential_binding("local.codehangar.qa-owner-b").unwrap();
        assert_eq!(
            first.account("qa-cli"),
            "automation-cli/v1/qa/local.codehangar.qa-owner-a/qa-cli"
        );
        assert_ne!(first.account_prefix(), second.account_prefix());
        for invalid in [
            "local.codehangar.desktop-test",
            "local.codehangar.qa-",
            "local.codehangar.qa-A",
            "local.codehangar.qa-/escape",
            "local.codehangar.qa-a..b",
            "local.codehangar.qa-.a",
            "local.codehangar.other",
        ] {
            assert!(
                automation_cli_credential_binding(invalid).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn qa_replace_and_revoke_cannot_touch_production_or_another_qa_pair() {
        fake_vault_reset();
        let production = automation_cli_credential_binding(PRODUCTION_APP_IDENTIFIER).unwrap();
        let qa_a = automation_cli_credential_binding("local.codehangar.qa-owner-a").unwrap();
        let qa_b = automation_cli_credential_binding("local.codehangar.qa-owner-b").unwrap();
        let production_account = production.account("qa-cli");
        let qa_a_account = qa_a.account("qa-cli");
        let qa_b_account = qa_b.account("qa-cli");
        let production_name = Name::Account(&production_account);
        let qa_a_name = Name::Account(&qa_a_account);
        let qa_b_name = Name::Account(&qa_b_account);

        for (name, secret) in [
            (production_name, "production-secret"),
            (qa_a_name, "qa-a-secret"),
            (qa_b_name, "qa-b-secret"),
        ] {
            assert!(matches!(
                create_if_absent_verified(name, secret).unwrap(),
                CreateIfAbsentOutcome::Written { .. }
            ));
        }
        let production_before = fingerprint(production_name).unwrap();
        let qa_a_before = fingerprint(qa_a_name).unwrap();
        let qa_b_before = fingerprint(qa_b_name).unwrap();
        let qa_a_after = replace_if_fingerprint_verified(qa_a_name, &qa_a_before, "qa-a-replaced")
            .unwrap()
            .unwrap();
        assert_eq!(
            fingerprint(production_name).as_deref(),
            Some(production_before.as_str())
        );
        assert_eq!(
            fingerprint(qa_b_name).as_deref(),
            Some(qa_b_before.as_str())
        );
        assert!(delete_if_fingerprint(qa_a_name, &qa_a_after).unwrap());
        assert!(read(qa_a_name).is_none());
        assert_eq!(
            read(production_name).as_deref().map(String::as_str),
            Some("production-secret")
        );
        assert_eq!(
            read(qa_b_name).as_deref().map(String::as_str),
            Some("qa-b-secret")
        );
    }
}
