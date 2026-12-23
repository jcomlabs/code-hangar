use hangar_agent::{
    AgentRequest, AgentResponse, LocalAgentClient, LocalAgentTransportError, PROTOCOL_VERSION,
};
use hangar_credentials::vault::{self, Name};
use serde_json::Value;

use crate::args::Invocation;
use crate::descriptor;
use crate::output::{
    redact_sensitive_text, sanitize_public_message, CliError, EXIT_AUTHENTICATION,
    EXIT_BROKER_UNAVAILABLE, EXIT_INTERNAL, EXIT_NOT_FOUND, EXIT_POLICY,
    EXIT_PROTOCOL_OR_TRANSPORT, EXIT_STALE_OR_REPLAY, EXIT_TIMEOUT,
};

#[derive(Debug, Clone)]
pub(crate) struct InvokeResult {
    pub status: String,
    pub request_id: Option<String>,
    pub client_request_id: Option<String>,
    pub data: Value,
    pub warnings: Vec<String>,
}

/// How long a command waits for Code Hangar's answer. Reading a long history of AI
/// conversations, or a person's answer to a Windows question, takes more than the few seconds
/// that reaching the program does. The same wait as the MCP server's for a request.
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(90);

pub(crate) fn invoke(invocation: &Invocation) -> Result<InvokeResult, CliError> {
    let command = invocation.command.label();
    if let Some(data) = invocation.command.local_data() {
        return Ok(InvokeResult {
            status: "ok".to_string(),
            request_id: None,
            client_request_id: None,
            data,
            warnings: Vec::new(),
        });
    }

    let session = descriptor::load(command)?;
    let client = LocalAgentClient::new(session.endpoint, session.server)
        .map_err(|error| transport_error(command, error, None))?;

    // Prove the exact live broker before loading a credential into this process.
    let status_request_id = request_id()?;
    let status_response = client
        .call(&AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: status_request_id.clone(),
            token: None,
            method: hangar_agent::AgentMethod::Status,
            params: serde_json::json!({}),
        })
        .map_err(|error| transport_error(command, error, Some(status_request_id.clone())))?;
    let status_value = response_value(command, status_response, &[], None)?;

    let method = invocation.command.method().ok_or_else(|| {
        CliError::new(
            command,
            "internal_error",
            "The selected command has no fixed broker method.",
            false,
            EXIT_INTERNAL,
        )
    })?;
    if method == hangar_agent::AgentMethod::Status {
        return Ok(success_result(
            command,
            status_request_id,
            None,
            status_value,
        ));
    }

    let request_id = request_id()?;
    let client_request_id = invocation
        .command
        .params()
        .get("clientRequestId")
        .and_then(Value::as_str)
        .map(str::to_string);
    if !invocation.command.requires_authentication() {
        let response = client
            .call(&AgentRequest {
                protocol: PROTOCOL_VERSION.to_string(),
                request_id: request_id.clone(),
                token: None,
                method: method.clone(),
                params: invocation.command.params(),
            })
            .map_err(|error| {
                transport_error(command, error, Some(request_id.clone()))
                    .with_request_ids(Some(request_id.clone()), client_request_id.clone())
            })?;
        let value = response_value(command, response, &[], client_request_id.clone())?;
        return Ok(success_result(
            command,
            request_id,
            client_request_id,
            value,
        ));
    }

    let account = descriptor::credential_account(command, &invocation.profile)?;
    #[cfg(all(windows, feature = "synthetic-e2e", debug_assertions))]
    if let Some(token) = descriptor::synthetic_e2e_credential(command)? {
        if !vault::uses_fake_vault() {
            return Err(CliError::new(
                command,
                "synthetic_e2e_rejected",
                "The isolated synthetic CLI test vault was not active.",
                false,
                EXIT_INTERNAL,
            ));
        }
        vault::fake_vault_put(&account, token.as_str());
    }
    let token = vault::read(Name::Account(&account)).ok_or_else(|| {
        CliError::new(
            command,
            "authentication_required",
            "This CLI profile has no paired Code Hangar credential. Pair it in Code Hangar AI Connector.",
            false,
            EXIT_AUTHENTICATION,
        )
    })?;
    if token.is_empty()
        || token.len() > hangar_agent::MAX_TOKEN_BYTES
        || token.chars().any(char::is_control)
    {
        return Err(CliError::new(
            command,
            "authentication_rejected",
            "The paired Code Hangar credential has an invalid shape. Revoke and pair this CLI profile again.",
            false,
            EXIT_AUTHENTICATION,
        ));
    }

    let client = client
        .with_answer_timeout(ANSWER_WAIT)
        .map_err(|error| transport_error(command, error, Some(request_id.clone())))?;
    let mut request = SensitiveRequest(AgentRequest {
        protocol: PROTOCOL_VERSION.to_string(),
        request_id: request_id.clone(),
        token: Some(token.to_string()),
        method,
        params: invocation.command.params(),
    });
    let response = client.call(&request.0).map_err(|error| {
        transport_error(command, error, Some(request_id.clone()))
            .with_secrets(&[token.as_str()])
            .with_request_ids(Some(request_id.clone()), client_request_id.clone())
    });
    // Drop the request's second token copy immediately after the exchange. The
    // Credential Manager Secret copy is independently zeroized on this scope's exit.
    wipe_request_token(&mut request.0);
    let response = response?;
    let value = response_value(
        command,
        response,
        &[token.as_str()],
        client_request_id.clone(),
    )?;
    Ok(success_result(
        command,
        request_id,
        client_request_id,
        value,
    ))
}

fn request_id() -> Result<String, CliError> {
    hangar_agent::random_token(12)
        .map(|random| format!("cli-{random}"))
        .map_err(|_| {
            CliError::new(
                "unknown",
                "internal_error",
                "Windows could not generate a secure request identifier.",
                false,
                EXIT_INTERNAL,
            )
        })
}

fn response_value(
    command: &str,
    response: AgentResponse,
    secrets: &[&str],
    client_request_id: Option<String>,
) -> Result<Value, CliError> {
    if !response.ok {
        let message = sanitize_public_message(
            response
                .error
                .as_deref()
                .unwrap_or("The Code Hangar broker refused the request."),
            secrets,
        );
        return Err(classify_server_error(command, &message)
            .with_request_ids(Some(response.request_id), client_request_id));
    }
    let mut value = response.result.unwrap_or(Value::Null);
    scrub_result(&mut value, secrets);
    Ok(value)
}

fn success_result(
    _command: &str,
    request_id: String,
    client_request_id: Option<String>,
    data: Value,
) -> InvokeResult {
    let status = match data.get("status").and_then(Value::as_str) {
        Some("queued" | "pending" | "awaiting_human") => "awaiting_human",
        Some("processing") => "processing",
        Some("approved") => "approved",
        Some("rejected") => "rejected",
        _ => "ok",
    };
    let warnings = data
        .get("warnings")
        .and_then(Value::as_array)
        .map(|warnings| {
            warnings
                .iter()
                .filter_map(Value::as_str)
                .take(32)
                .map(|warning| sanitize_public_message(warning, &[]))
                .collect()
        })
        .unwrap_or_default();
    InvokeResult {
        status: status.to_string(),
        request_id: Some(request_id),
        client_request_id,
        data,
        warnings,
    }
}

fn transport_error(
    command: &str,
    error: LocalAgentTransportError,
    request_id: Option<String>,
) -> CliError {
    let (code, message, retryable, exit_code) = match error {
        LocalAgentTransportError::Unavailable(_) => (
            "broker_unavailable",
            "The Code Hangar desktop broker is not available. Open Code Hangar AI Connector and try again.",
            true,
            EXIT_BROKER_UNAVAILABLE,
        ),
        LocalAgentTransportError::Timeout(_) => (
            "broker_timeout",
            // Not retryable: Code Hangar may still be doing it, so asking again could do it twice.
            "Code Hangar didn't answer in time and may still be doing this. Check the result, for example with `code-hangar requests`, before you ask again.",
            false,
            EXIT_TIMEOUT,
        ),
        LocalAgentTransportError::Identity(_) => (
            "peer_identity_rejected",
            "The live local broker does not match the protected Code Hangar session descriptor.",
            false,
            EXIT_PROTOCOL_OR_TRANSPORT,
        ),
        LocalAgentTransportError::InvalidInput(_) => (
            "protocol_error",
            "The fixed CLI request did not satisfy the local broker protocol.",
            false,
            EXIT_PROTOCOL_OR_TRANSPORT,
        ),
        LocalAgentTransportError::Protocol(_) => (
            "protocol_error",
            "The verified Code Hangar broker returned an invalid local protocol response.",
            false,
            EXIT_PROTOCOL_OR_TRANSPORT,
        ),
        LocalAgentTransportError::Io(_) => (
            "transport_error",
            "The verified Code Hangar broker connection failed locally.",
            true,
            EXIT_PROTOCOL_OR_TRANSPORT,
        ),
    };
    CliError::new(command, code, message, retryable, exit_code).with_request_ids(request_id, None)
}

fn classify_server_error(command: &str, message: &str) -> CliError {
    // "Nothing was changed" ends many refusals and says nothing about something being stale.
    let lower = message
        .to_ascii_lowercase()
        .replace("nothing was changed", "")
        .replace("nothing has changed", "")
        .replace("nothing changed", "");
    let (code, exit_code) = if [
        "access key",
        "authentication",
        "credential",
        "connect this app again",
        "paired",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        ("authentication_rejected", EXIT_AUTHENTICATION)
    } else if [
        "expired",
        "already used",
        "replay",
        "idempotency",
        "changed",
        "new inspection",
        "inspection was already",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        ("stale_or_replayed", EXIT_STALE_OR_REPLAY)
    } else if [
        "not found",
        "doesn't exist",
        "does not exist",
        "has no item",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
    {
        ("not_found", EXIT_NOT_FOUND)
    } else {
        ("policy_rejected", EXIT_POLICY)
    };
    CliError::new(command, code, message, false, exit_code)
}

fn scrub_result(value: &mut Value, secrets: &[&str]) {
    match value {
        Value::Object(object) => {
            object.retain(|key, child| {
                let normalized = key
                    .bytes()
                    .filter(|byte| byte.is_ascii_alphanumeric())
                    .map(|byte| byte.to_ascii_lowercase() as char)
                    .collect::<String>();
                let forbidden = matches!(
                    normalized.as_str(),
                    "token"
                        | "accesstoken"
                        | "credential"
                        | "credentialvalue"
                        | "apikey"
                        | "secret"
                        | "password"
                        | "authorization"
                        | "endpoint"
                        | "serverendpoint"
                        | "profilepath"
                        | "descriptorpath"
                );
                if !forbidden {
                    scrub_result(child, secrets);
                }
                !forbidden
            });
        }
        Value::Array(items) => {
            for item in items {
                scrub_result(item, secrets);
            }
        }
        Value::String(text) => {
            *text = redact_sensitive_text(text, secrets);
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

struct SensitiveRequest(AgentRequest);

impl Drop for SensitiveRequest {
    fn drop(&mut self) {
        wipe_request_token(&mut self.0);
    }
}

fn wipe_request_token(request: &mut AgentRequest) {
    if let Some(mut token) = request.token.take() {
        wipe_string(&mut token);
    }
}

fn wipe_string(value: &mut String) {
    // SAFETY: the vector remains valid and keeps the same UTF-8 bytes until it
    // is dropped immediately after this loop. Volatile writes prevent elision.
    for byte in unsafe { value.as_mut_vec() } {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_classification_matches_the_public_contract() {
        assert_eq!(
            classify_server_error("projects", "This access key was removed.").exit_code,
            EXIT_AUTHENTICATION
        );
        assert_eq!(
            classify_server_error("projects", "This scope is not enabled.").exit_code,
            EXIT_POLICY
        );
        assert_eq!(
            classify_server_error(
                "cleanup request-review",
                "The inspection already used or expired."
            )
            .exit_code,
            EXIT_STALE_OR_REPLAY
        );
        assert_eq!(
            classify_server_error("context", "Project was not found.").exit_code,
            EXIT_NOT_FOUND
        );
        // A refusal that ends "Nothing was changed" is a refusal, not something stale.
        assert_eq!(
            classify_server_error(
                "ask delete-files",
                "That folder is private. Nothing was changed."
            )
            .exit_code,
            EXIT_POLICY
        );
        assert_eq!(
            classify_server_error("ask delete-files", "The file changed. Nothing was changed.")
                .exit_code,
            EXIT_STALE_OR_REPLAY
        );
    }

    #[test]
    fn a_late_answer_is_never_offered_as_safe_to_repeat() {
        let error = transport_error(
            "ask backup",
            LocalAgentTransportError::Timeout("response read".to_string()),
            None,
        );
        assert_eq!(error.exit_code, EXIT_TIMEOUT);
        let answer = crate::output::OutputEnvelope::failure(error);
        assert!(!answer.error.unwrap().retryable);
    }

    #[test]
    fn broker_results_never_forward_credentials_endpoints_or_profile_paths() {
        let secret = "synthetic-cli-secret-0001";
        let mut value = serde_json::json!({
            "token": secret,
            "endpoint": "\\\\.\\pipe\\private",
            "profilePath": "C:\\private",
            "nested": {
                "message": format!("reflected {secret}"),
                "inspectionId": "a".repeat(64)
            }
        });
        scrub_result(&mut value, &[secret]);
        let encoded = serde_json::to_string(&value).unwrap();
        assert!(!encoded.contains(secret));
        assert!(!encoded.contains("endpoint"));
        assert!(!encoded.contains("profilePath"));
        assert_eq!(value["nested"]["inspectionId"], "a".repeat(64));
    }

    #[test]
    fn sensitive_request_token_is_taken_and_wiped_from_the_envelope() {
        let mut request = AgentRequest {
            protocol: PROTOCOL_VERSION.to_string(),
            request_id: "cli-test".to_string(),
            token: Some("synthetic-secret".to_string()),
            method: hangar_agent::AgentMethod::WhoAmI,
            params: serde_json::json!({}),
        };
        wipe_request_token(&mut request);
        assert!(request.token.is_none());
    }

    #[test]
    fn cleanup_replay_status_never_turns_terminal_state_back_into_awaiting_human() {
        for (server_status, public_status) in [
            ("pending", "awaiting_human"),
            ("processing", "processing"),
            ("approved", "approved"),
            ("rejected", "rejected"),
        ] {
            let result = success_result(
                "cleanup request-review",
                "request-1".to_string(),
                Some("client-1".to_string()),
                serde_json::json!({ "status": server_status }),
            );
            assert_eq!(result.status, public_status);
        }

        let unrelated = success_result(
            "projects",
            "request-2".to_string(),
            None,
            serde_json::json!({ "status": "ready" }),
        );
        assert_eq!(unrelated.status, "ok");
    }
}
