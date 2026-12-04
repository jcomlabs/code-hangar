//! QA-only explicit start/cancel protocol. No scanner or filesystem policy lives here.
use std::io::{BufRead, Read};
use std::sync::{Arc, Condvar, Mutex};

const MAX_COMMAND_BYTES: u64 = 4096;

#[derive(Default)]
struct State {
    ready: bool,
    started: bool,
    finished: bool,
    cancelled: Option<String>,
}

#[derive(Clone)]
pub struct Control {
    run_id: String,
    inner: Arc<(Mutex<State>, Condvar)>,
}

impl Control {
    pub fn new(run_id: String) -> Self {
        Self {
            run_id,
            inner: Arc::new((Mutex::new(State::default()), Condvar::new())),
        }
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn cancel(&self, reason: String) {
        let mut state = self.inner.0.lock().unwrap();
        if !state.finished && state.cancelled.is_none() {
            state.cancelled = Some(reason);
        }
        self.inner.1.notify_all();
    }

    pub fn cancellation_reason(&self) -> Option<String> {
        self.inner.0.lock().unwrap().cancelled.clone()
    }

    pub fn check(&self) -> Result<(), String> {
        match self.cancellation_reason() {
            Some(reason) => Err(format!("Control cancelled: {reason}")),
            None => Ok(()),
        }
    }

    pub fn publish_ready(
        &self,
        publish: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        // Hold this lock until readiness is flushed. A coordinator responding to
        // that event cannot race a still-not-ready state in the input reader.
        let mut state = self.inner.0.lock().unwrap();
        if let Some(reason) = &state.cancelled {
            return Err(format!("Control cancelled: {reason}"));
        }
        if state.ready || state.started || state.finished {
            return Err("Readiness may only be published once".into());
        }
        publish()?;
        state.ready = true;
        Ok(())
    }

    fn command(&self, command: &str) {
        if command == "cancel" {
            self.cancel("explicit cancel command".into());
            return;
        }
        let mut state = self.inner.0.lock().unwrap();
        if state.finished || state.cancelled.is_some() {
            return;
        }
        let expected = format!("start {}", self.run_id);
        if command != expected || !state.ready || state.started {
            state.cancelled = Some("invalid, stale, early or repeated start command".into());
        } else {
            state.started = true;
        }
        self.inner.1.notify_all();
    }

    pub fn read_commands(&self, mut input: impl BufRead) {
        loop {
            let mut bytes = Vec::new();
            let read = input
                .by_ref()
                .take(MAX_COMMAND_BYTES + 1)
                .read_until(b'\n', &mut bytes);
            match read {
                Err(error) => {
                    self.cancel(format!("stdin failed: {error}"));
                    return;
                }
                Ok(0) => {
                    self.cancel("stdin EOF".into());
                    return;
                }
                Ok(_) if bytes.len() as u64 > MAX_COMMAND_BYTES || bytes.last() != Some(&b'\n') => {
                    self.cancel("oversized or unterminated control command".into());
                    return;
                }
                Ok(_) => {}
            }
            let Ok(line) = std::str::from_utf8(&bytes) else {
                self.cancel("control command is not UTF-8".into());
                return;
            };
            self.command(line.trim_end_matches(['\r', '\n']));
            if self.cancellation_reason().is_some() {
                return;
            }
        }
    }

    pub fn wait_for_start(&self) -> Result<(), String> {
        let mut state = self.inner.0.lock().unwrap();
        while !state.started && state.cancelled.is_none() {
            state = self.inner.1.wait(state).unwrap();
        }
        match &state.cancelled {
            Some(reason) => Err(format!("Control cancelled: {reason}")),
            None => Ok(()),
        }
    }

    pub fn finish_after_cleanup(&self) -> Result<(), String> {
        let mut state = self.inner.0.lock().unwrap();
        if let Some(reason) = &state.cancelled {
            return Err(format!("Control cancelled: {reason}"));
        }
        if !state.started {
            return Err("No measurement was authorized".into());
        }
        state.finished = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn ready() -> Control {
        let control = Control::new("owned-run".into());
        control.publish_ready(|| Ok(())).unwrap();
        control
    }

    #[test]
    fn readiness_does_not_authorize_a_scan() {
        let control = ready();
        assert!(!control.inner.0.lock().unwrap().started);
        assert!(control.finish_after_cleanup().is_err());
        control.command("start owned-run");
        control.wait_for_start().unwrap();
        control.finish_after_cleanup().unwrap();
    }

    #[test]
    fn early_stale_and_repeated_starts_are_refused() {
        let early = Control::new("owned-run".into());
        early.command("start owned-run");
        assert!(early.check().is_err());
        let stale = ready();
        stale.command("start another-run");
        assert!(stale.wait_for_start().is_err());
        let repeated = ready();
        repeated.command("start owned-run");
        repeated.command("start owned-run");
        assert!(repeated.check().is_err());
    }

    #[test]
    fn cancel_and_eof_never_publish_success() {
        for input in [b"cancel\n".as_slice(), b"", b"start owned-run\n"] {
            let control = ready();
            control.read_commands(Cursor::new(input));
            assert!(control.wait_for_start().is_err());
            assert!(control.finish_after_cleanup().is_err());
        }
    }

    #[test]
    fn malformed_or_unbounded_control_input_fails_closed() {
        for bytes in [
            vec![b'x'; MAX_COMMAND_BYTES as usize + 1],
            b"start owned-run".to_vec(),
            b"anything\n".to_vec(),
            vec![0xff, b'\n'],
        ] {
            let control = ready();
            control.read_commands(Cursor::new(bytes));
            assert!(control.check().is_err());
        }
    }

    #[test]
    fn failed_readiness_output_cannot_authorize_a_scan() {
        let control = Control::new("owned-run".into());
        assert!(control
            .publish_ready(|| Err("closed stdout".into()))
            .is_err());
        control.command("start owned-run");
        assert!(control.check().is_err());
    }

    #[test]
    fn eof_after_verified_completion_does_not_reclassify_it() {
        let control = ready();
        control.command("start owned-run");
        control.finish_after_cleanup().unwrap();
        control.read_commands(Cursor::new(b""));
        control.check().unwrap();
    }

    #[test]
    fn barrier_really_waits_for_a_matching_explicit_command() {
        let control = ready();
        let waiter = control.clone();
        let (send, receive) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || send.send(waiter.wait_for_start()).unwrap());
        assert!(receive
            .recv_timeout(std::time::Duration::from_millis(20))
            .is_err());
        control.command("start owned-run");
        receive
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap()
            .unwrap();
        thread.join().unwrap();
    }

    #[test]
    fn setup_and_barrier_cancellation_clean_owned_trees_without_touching_a_sibling() {
        for (at_barrier, input) in [
            (false, ""),
            (false, "cancel\n"),
            (true, ""),
            (true, "cancel\n"),
            (true, "start stale-run\n"),
        ] {
            let parent = tempfile::tempdir().unwrap();
            let sentinel = parent.path().join("preexisting.txt");
            std::fs::write(&sentinel, b"keep").unwrap();
            let owned =
                crate::files::OwnedDirectory::create(parent.path(), "owned-control-test-").unwrap();
            let owned_path = owned.path.clone();
            let file = owned.path.join("nested").join("fixture.md");
            owned.ensure_parent(&file).unwrap();
            std::fs::write(file, b"synthetic").unwrap();
            let control = Control::new("owned-run".into());
            if at_barrier {
                control.publish_ready(|| Ok(())).unwrap();
            }
            control.read_commands(Cursor::new(input));
            let output =
                crate::finish_owned_run(owned, &control, Err("cancelled setup/barrier".into()));
            assert_eq!(output["kind"], "scanner-only-ab-stopped");
            assert_eq!(output["outcome"], "cancelled");
            assert_eq!(output["containerCleanup"], "verified-removed");
            assert!(output.get("allPairsEquivalent").is_none());
            assert!(!owned_path.exists());
            assert_eq!(std::fs::read(sentinel).unwrap(), b"keep");
            parent.close().unwrap();
        }
    }

    #[test]
    fn cancellation_before_publication_cleans_but_refuses_a_success_payload() {
        let parent = tempfile::tempdir().unwrap();
        let owned =
            crate::files::OwnedDirectory::create(parent.path(), "owned-control-test-").unwrap();
        let owned_path = owned.path.clone();
        let control = ready();
        control.command("start owned-run");
        control.command("cancel");
        let output = crate::finish_owned_run(
            owned,
            &control,
            Ok(serde_json::json!({
                "kind": "scanner-only-ab-result", "allPairsEquivalent": true
            })),
        );
        assert_eq!(output["kind"], "scanner-only-ab-stopped");
        assert!(output.get("allPairsEquivalent").is_none());
        assert!(!owned_path.exists());
        parent.close().unwrap();
    }
}
