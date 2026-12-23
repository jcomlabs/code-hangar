use serde::Serialize;
use serde_json::Value;

use crate::OUTPUT_SCHEMA;

pub(crate) const EXIT_USAGE: i32 = 2;
pub(crate) const EXIT_AUTHENTICATION: i32 = 10;
pub(crate) const EXIT_POLICY: i32 = 11;
pub(crate) const EXIT_STALE_OR_REPLAY: i32 = 12;
pub(crate) const EXIT_NOT_FOUND: i32 = 13;
pub(crate) const EXIT_BROKER_UNAVAILABLE: i32 = 20;
pub(crate) const EXIT_PROTOCOL_OR_TRANSPORT: i32 = 21;
pub(crate) const EXIT_TIMEOUT: i32 = 22;
pub(crate) const EXIT_INTERNAL: i32 = 70;

const MAX_PUBLIC_ERROR_CHARS: usize = 2_048;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ErrorBody {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutputEnvelope {
    pub schema: &'static str,
    pub ok: bool,
    pub command: String,
    pub status: String,
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub data: Option<Value>,
    pub warnings: Vec<String>,
    pub error: Option<ErrorBody>,
}

impl OutputEnvelope {
    pub(crate) fn success(command: String, result: crate::broker::InvokeResult) -> Self {
        Self {
            schema: OUTPUT_SCHEMA,
            ok: true,
            command,
            status: result.status,
            request_id: result.request_id,
            client_request_id: result.client_request_id,
            data: Some(result.data),
            warnings: result.warnings,
            error: None,
        }
    }

    pub(crate) fn failure(error: CliError) -> Self {
        let details = *error.details;
        Self {
            schema: OUTPUT_SCHEMA,
            ok: false,
            command: details.command,
            status: "failed".to_string(),
            request_id: details.request_id,
            client_request_id: details.client_request_id,
            data: None,
            warnings: Vec::new(),
            error: Some(ErrorBody {
                code: details.code,
                message: details.message,
                retryable: details.retryable,
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliError {
    pub exit_code: i32,
    details: Box<CliErrorDetails>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliErrorDetails {
    command: String,
    code: String,
    message: String,
    retryable: bool,
    request_id: Option<String>,
    client_request_id: Option<String>,
}

impl CliError {
    pub(crate) fn new(
        command: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
        exit_code: i32,
    ) -> Self {
        Self {
            exit_code,
            details: Box::new(CliErrorDetails {
                command: safe_command(command.into()),
                code: safe_code(code.into()),
                message: sanitize_public_message(&message.into(), &[]),
                retryable,
                request_id: None,
                client_request_id: None,
            }),
        }
    }

    pub(crate) fn with_secrets(mut self, secrets: &[&str]) -> Self {
        self.details.message = sanitize_public_message(&self.details.message, secrets);
        self
    }

    pub(crate) fn usage(message: impl Into<String>) -> Self {
        Self::new("unknown", "invalid_arguments", message, false, EXIT_USAGE)
    }

    pub(crate) fn with_request_ids(
        mut self,
        request_id: Option<String>,
        client_request_id: Option<String>,
    ) -> Self {
        self.details.request_id = request_id.filter(|value| safe_public_id(value));
        self.details.client_request_id = client_request_id.filter(|value| safe_public_id(value));
        self
    }
}

fn safe_command(value: String) -> String {
    if value.is_empty()
        || value.len() > 80
        || !value
            .chars()
            .all(|character| character.is_ascii_lowercase() || matches!(character, '-' | ' '))
    {
        "unknown".to_string()
    } else {
        value
    }
}

fn safe_code(value: String) -> String {
    if value.is_empty()
        || value.len() > 80
        || !value
            .chars()
            .all(|character| character.is_ascii_lowercase() || character == '_')
    {
        "internal_error".to_string()
    } else {
        value
    }
}

fn safe_public_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':'))
}

/// Remove exact secrets and common credential-bearing fragments from public
/// diagnostics, then bound the result. The CLI never intentionally logs a token;
/// this also protects against a compromised broker reflecting one in an error.
pub(crate) fn sanitize_public_message(message: &str, secrets: &[&str]) -> String {
    let mut sanitized = redact_sensitive_text(message, secrets);
    sanitized = sanitized
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\r' | '\t'))
        .take(MAX_PUBLIC_ERROR_CHARS)
        .collect();
    if sanitized.trim().is_empty() {
        "The operation failed without a safe diagnostic.".to_string()
    } else {
        sanitized
    }
}

pub(crate) fn redact_sensitive_text(message: &str, secrets: &[&str]) -> String {
    let mut sanitized = message.replace('\0', "");
    for secret in secrets.iter().copied().filter(|secret| !secret.is_empty()) {
        sanitized = sanitized.replace(secret, "[redacted]");
    }
    sanitized = redact_labeled_value(&sanitized, "bearer ");
    sanitized = redact_labeled_value(&sanitized, "token=");
    sanitized = redact_labeled_value(&sanitized, "token: ");
    sanitized
}

fn redact_labeled_value(value: &str, label: &str) -> String {
    let lowercase = value.to_ascii_lowercase();
    let label_lower = label.to_ascii_lowercase();
    let mut output = String::with_capacity(value.len());
    let mut offset = 0_usize;
    while let Some(relative) = lowercase[offset..].find(&label_lower) {
        let start = offset + relative;
        output.push_str(&value[offset..start]);
        output.push_str(&value[start..start + label.len()]);
        output.push_str("[redacted]");
        let mut end = start + label.len();
        while end < value.len() {
            let byte = value.as_bytes()[end];
            if byte.is_ascii_whitespace() || matches!(byte, b',' | b';' | b'\'' | b'\"') {
                break;
            }
            end += 1;
        }
        offset = end;
    }
    output.push_str(&value[offset..]);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_labeled_secrets_are_redacted_and_bounded() {
        let secret = "synthetic-secret-that-must-not-escape";
        let input = format!(
            "reflected {secret}; Bearer abc.def; token=qwerty; {}",
            "x".repeat(4_000)
        );
        let output = sanitize_public_message(&input, &[secret]);
        assert!(!output.contains(secret));
        assert!(!output.contains("abc.def"));
        assert!(!output.contains("qwerty"));
        assert!(output.chars().count() <= MAX_PUBLIC_ERROR_CHARS);
    }

    #[test]
    fn envelopes_have_exact_success_or_error_shape() {
        let success = serde_json::to_value(OutputEnvelope::success(
            "projects".to_string(),
            crate::broker::InvokeResult {
                status: "ok".to_string(),
                request_id: Some("cli-test".to_string()),
                client_request_id: None,
                data: serde_json::json!({"projects": []}),
                warnings: Vec::new(),
            },
        ))
        .unwrap();
        assert_eq!(success["schema"], OUTPUT_SCHEMA);
        assert_eq!(success["ok"], true);
        assert_eq!(success["status"], "ok");
        assert!(success["error"].is_null());

        let failure =
            serde_json::to_value(OutputEnvelope::failure(CliError::usage("bad"))).unwrap();
        assert_eq!(failure["ok"], false);
        assert_eq!(failure["status"], "failed");
        assert!(failure["data"].is_null());
        assert_eq!(failure["error"]["code"], "invalid_arguments");
        assert!(failure.get("token").is_none());
        assert!(failure.get("endpoint").is_none());
        assert!(failure.get("profilePath").is_none());
    }
}
