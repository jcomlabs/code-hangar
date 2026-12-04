//! `code-hangar`: a Connector-only, local named-pipe client for AI tools.
//!
//! This binary deliberately contains no catalog, database or mutation code. It
//! can ask the running desktop broker to read scoped information or to queue a
//! cleanup request for a person's review. Cleanup execution and approval remain
//! inside the desktop application's existing native gates.

#[cfg(test)]
extern crate hangar_test_fixtures as _;

mod args;
mod broker;
mod descriptor;
mod output;

use std::ffi::OsString;
use std::io::{self, Write};

use output::{CliError, OutputEnvelope, EXIT_INTERNAL};

pub const OUTPUT_SCHEMA: &str = "codehangar/cli-response/1";

/// Run one CLI invocation and emit exactly one JSON document to stdout.
pub fn run(arguments: impl IntoIterator<Item = OsString>) -> i32 {
    let stdout = io::stdout();
    let mut lock = stdout.lock();
    run_with_writer(arguments, &mut lock)
}

fn run_with_writer(arguments: impl IntoIterator<Item = OsString>, writer: &mut impl Write) -> i32 {
    let outcome = execute(arguments);
    let (envelope, exit_code) = match outcome {
        Ok(success) => (OutputEnvelope::success(success.command, success.result), 0),
        Err(error) => {
            let exit_code = error.exit_code;
            (OutputEnvelope::failure(error), exit_code)
        }
    };

    // Every field has an infallible JSON representation. Retain one fixed
    // fallback to preserve the one-envelope stdout contract if that changes.
    let encoded = serde_json::to_vec(&envelope).unwrap_or_else(|_| {
        br#"{"schema":"codehangar/cli-response/1","ok":false,"command":"unknown","status":"failed","requestId":null,"clientRequestId":null,"data":null,"warnings":[],"error":{"code":"internal_error","message":"The CLI could not encode its result.","retryable":false}}"#.to_vec()
    });
    if writer
        .write_all(&encoded)
        .and_then(|_| writer.write_all(b"\n"))
        .and_then(|_| writer.flush())
        .is_err()
    {
        // stdout is the machine protocol. Never report success if the one
        // response document was not completely delivered; a second envelope
        // could only make a partial stream more ambiguous.
        EXIT_INTERNAL
    } else {
        exit_code
    }
}

struct Success {
    command: String,
    result: broker::InvokeResult,
}

fn execute(arguments: impl IntoIterator<Item = OsString>) -> Result<Success, CliError> {
    let invocation = args::Invocation::parse(arguments)?;
    let command_label = invocation.command.label().to_string();
    let result = broker::invoke(&invocation)?;
    Ok(Success {
        command: command_label,
        result,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FailingWriter {
        bytes: Vec<u8>,
        fail_write: bool,
        fail_flush: bool,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            if self.fail_write {
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "synthetic write failure",
                ))
            } else {
                self.bytes.extend_from_slice(buffer);
                Ok(buffer.len())
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            if self.fail_flush {
                Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "synthetic flush failure",
                ))
            } else {
                Ok(())
            }
        }
    }

    fn arguments(values: &[&str]) -> Vec<OsString> {
        values.iter().map(OsString::from).collect()
    }

    #[test]
    fn success_is_exactly_one_newline_terminated_json_document() {
        let mut output = FailingWriter::default();
        assert_eq!(
            run_with_writer(arguments(&["code-hangar", "help"]), &mut output),
            0
        );
        assert_eq!(output.bytes.last(), Some(&b'\n'));
        assert_eq!(
            output.bytes.iter().filter(|byte| **byte == b'\n').count(),
            1
        );
        let envelope: serde_json::Value =
            serde_json::from_slice(&output.bytes[..output.bytes.len() - 1]).unwrap();
        assert_eq!(envelope["schema"], OUTPUT_SCHEMA);
        assert_eq!(envelope["ok"], true);
        assert_eq!(envelope["command"], "help");
    }

    #[test]
    fn usage_failure_is_still_exactly_one_json_document() {
        let mut output = FailingWriter::default();
        assert_eq!(
            run_with_writer(arguments(&["code-hangar", "unknown-command"]), &mut output),
            output::EXIT_USAGE
        );
        assert_eq!(
            output.bytes.iter().filter(|byte| **byte == b'\n').count(),
            1
        );
        let envelope: serde_json::Value = serde_json::from_slice(&output.bytes).unwrap();
        assert_eq!(envelope["ok"], false);
        assert_eq!(envelope["error"]["code"], "invalid_arguments");
    }

    #[test]
    fn stdout_write_or_flush_failure_never_returns_the_nominal_exit_code() {
        let mut write_failure = FailingWriter {
            fail_write: true,
            ..FailingWriter::default()
        };
        assert_eq!(
            run_with_writer(arguments(&["code-hangar", "help"]), &mut write_failure),
            EXIT_INTERNAL
        );

        let mut flush_failure = FailingWriter {
            fail_flush: true,
            ..FailingWriter::default()
        };
        assert_eq!(
            run_with_writer(arguments(&["code-hangar", "help"]), &mut flush_failure),
            EXIT_INTERNAL
        );
        assert_eq!(
            flush_failure
                .bytes
                .iter()
                .filter(|byte| **byte == b'\n')
                .count(),
            1
        );
    }
}
