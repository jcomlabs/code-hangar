use crate::{local_intelligence::model_root, review_evidence::evidence_from_plan, AppState};
use hangar_intelligence::{
    assess, packs, BackendResponse, Calibration, DecisionAssessment, EvidenceBundle,
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DecisionJobStatus {
    pub job_id: String,
    pub state: String,
    pub assessment: Option<DecisionAssessment>,
}
struct Record {
    status: DecisionJobStatus,
    cancel: Arc<AtomicBool>,
    created: Instant,
}
#[derive(Clone, Default)]
pub struct DecisionJobs {
    records: Arc<Mutex<BTreeMap<u64, Record>>>,
    sequence: Arc<AtomicU64>,
    busy: Arc<AtomicBool>,
}

impl DecisionJobs {
    pub fn invalidate(&self) -> Result<(), String> {
        let mut records = self
            .records
            .lock()
            .map_err(|_| "Analysis state unavailable.")?;
        for record in records.values_mut() {
            record.cancel.store(true, Ordering::Release);
            record.status.state = "cancelled".into();
            record.status.assessment = None;
        }
        Ok(())
    }
}

pub fn decision_start(state: &AppState, plan_job_id: String) -> Result<String, String> {
    let preview = state
        .plan_jobs
        .status(&plan_job_id)
        .ok_or("Code Hangar can't find that cleanup check. Press Check again.")?;
    if preview.state != "completed" {
        return Err("Wait for the cleanup check to finish.".into());
    }
    let plan = preview.plan.ok_or("Missing review preview.")?;
    let plan = crate::review_evidence::plan_for_this_answer(state, plan)?;
    let evidence = evidence_from_plan(&plan);
    evidence.validate()?;
    let store = state.decision_jobs.clone();
    if store
        .busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return Err("Another local analysis is running. Cancel it or wait for completion.".into());
    }
    let number = store.sequence.fetch_add(1, Ordering::Relaxed) + 1;
    let job_id = format!("decision-{number}");
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut records = store
            .records
            .lock()
            .map_err(|_| "Analysis state unavailable.")?;
        while records.len() >= 20 {
            records.pop_first();
        }
        records.insert(
            number,
            Record {
                status: DecisionJobStatus {
                    job_id: job_id.clone(),
                    state: "running".into(),
                    assessment: None,
                },
                cancel: cancel.clone(),
                created: Instant::now(),
            },
        );
    }
    let state = state.clone();
    std::thread::spawn(move || {
        let output = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_worker(&state, &evidence, &cancel)
        }));
        let (response, calibration) =
            output.unwrap_or_else(|_| (Err("Worker unavailable.".into()), Calibration::default()));
        let assessment = assess(&evidence, response, &calibration, &cancel);
        if let Ok(mut records) = store.records.lock() {
            if let Some(record) = records.get_mut(&number) {
                record.status.state = assessment.state.clone();
                record.status.assessment = Some(assessment);
            }
        }
        store.busy.store(false, Ordering::Release);
    });
    Ok(job_id)
}
pub fn decision_status(state: &AppState, job_id: String) -> Result<DecisionJobStatus, String> {
    let number = job_id
        .strip_prefix("decision-")
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or("Unknown analysis.")?;
    let records = state
        .decision_jobs
        .records
        .lock()
        .map_err(|_| "Analysis state unavailable.")?;
    let record = records.get(&number).ok_or("Analysis expired.")?;
    if record.created.elapsed() > Duration::from_secs(300) {
        return Err("Analysis expired. Reload the evidence before continuing.".into());
    }
    Ok(record.status.clone())
}
pub fn decision_cancel(state: &AppState, job_id: String) -> Result<(), String> {
    let number = job_id
        .strip_prefix("decision-")
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or("Unknown analysis.")?;
    let mut records = state
        .decision_jobs
        .records
        .lock()
        .map_err(|_| "Analysis state unavailable.")?;
    if let Some(record) = records.get_mut(&number) {
        record.cancel.store(true, Ordering::Release);
        if record.status.state == "running" {
            record.status.state = "cancelling".into();
        }
    }
    Ok(())
}

fn run_worker(
    state: &AppState,
    evidence: &EvidenceBundle,
    cancel: &AtomicBool,
) -> (Result<BackendResponse, String>, Calibration) {
    let run = || -> Result<(BackendResponse, Calibration), String> {
        crate::local_intelligence::ensure_bundled_basic(state)?;
        let root = model_root(state)?;
        let active =
            std::fs::read_to_string(root.join("active.json")).map_err(|_| "No active model.")?;
        let profile: String =
            serde_json::from_str(&active).map_err(|_| "Invalid model selection.")?;
        let manifest = packs::catalog()
            .into_iter()
            .find(|m| m.profile == profile && m.calibration.qualified)
            .ok_or("No qualified model.")?;
        let directory = packs::installed_path(&root, &manifest);
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let installation = executable
            .parent()
            .ok_or("Missing installation directory.")?;
        let worker = installation.join("code-hangar-local-model.exe");
        packs::plain_path(&worker)?;
        // Release packaging supplies the exact signed worker hash at desktop build time.
        // No development/PATH/remote fallback is accepted by the installed application.
        let expected = option_env!("CODE_HANGAR_LOCAL_WORKER_SHA256")
            .ok_or("This build has no verified model worker.")?;
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let _image_lock = options.open(&worker).map_err(|e| e.to_string())?;
        if packs::digest_file(&worker)? != expected {
            return Err("Model worker integrity check failed.".into());
        }
        let mut command = Command::new(&worker);
        command
            .args([manifest.profile.as_str()])
            .arg(&directory)
            .arg(installation.join("local-runtime"))
            .current_dir(installation)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = WorkerChild(command.spawn().map_err(|e| e.to_string())?);
        let stdout = child.0.stdout.take().ok_or("Worker output unavailable.")?;
        let (send, receive) = std::sync::mpsc::sync_channel(2);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            for _ in 0..2 {
                let mut line = Vec::new();
                let result = (&mut reader)
                    .take(64 * 1024 + 1)
                    .read_until(b'\n', &mut line);
                if result.is_err() || line.len() > 64 * 1024 || !line.ends_with(b"\n") {
                    break;
                }
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let deadline = Instant::now() + Duration::from_secs(60);
        let read = || wait_for_worker(&receive, cancel, deadline);
        let ready: serde_json::Value =
            serde_json::from_slice(&read()?).map_err(|_| "Invalid worker handshake.")?;
        if ready != serde_json::json!({"state":"ready"}) {
            return Err("Model worker is not ready.".into());
        }
        let stdin = child.0.stdin.take().ok_or("Worker input unavailable.")?;
        let mut request = serde_json::to_vec(evidence).map_err(|e| e.to_string())?;
        request.push(b'\n');
        write_worker_request(stdin, request, cancel, deadline)?;
        let response: BackendResponse =
            serde_json::from_slice(&read()?).map_err(|_| "Invalid model response.")?;
        if response.model_id != manifest.model_id || response.model_revision != manifest.revision {
            return Err("Model identity mismatch.".into());
        }
        Ok((response, manifest.calibration))
    };
    match run() {
        Ok((response, calibration)) => (Ok(response), calibration),
        Err(error) => (Err(error), Calibration::default()),
    }
}

fn wait_for_worker<T>(
    receive: &std::sync::mpsc::Receiver<T>,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<T, String> {
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("Analysis cancelled.".into());
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("Analysis timed out.".into());
        }
        match receive.recv_timeout(remaining.min(Duration::from_millis(50))) {
            Ok(value) => return Ok(value),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => return Err("Model worker stopped.".into()),
        }
    }
}

fn write_worker_request(
    mut stdin: impl Write + Send + 'static,
    request: Vec<u8>,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<(), String> {
    // A ready worker can stop reading. Keep blocking pipe writes off the job's
    // control thread so cancellation/deadline can drop WorkerChild and close the
    // other end of the pipe, releasing this writer as well.
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let result = stdin.write_all(&request).and_then(|_| stdin.flush());
        let _ = send.send(result);
    });
    wait_for_worker(&receive, cancel, deadline)?.map_err(|e| e.to_string())
}

struct WorkerChild(std::process::Child);
impl Drop for WorkerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BlockedWriter(std::sync::mpsc::Receiver<()>, Option<Arc<AtomicBool>>);
    impl Write for BlockedWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            if let Some(cancel) = &self.1 {
                cancel.store(true, Ordering::Release);
            }
            let _ = self.0.recv();
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn blocked_request_write_obeys_timeout_and_cancellation() {
        for cancelled in [false, true] {
            let (release, blocked) = std::sync::mpsc::channel();
            let started = Instant::now();
            let cancel = Arc::new(AtomicBool::new(false));
            let error = write_worker_request(
                BlockedWriter(blocked, cancelled.then(|| cancel.clone())),
                vec![b'x'; 128 * 1024],
                &cancel,
                started + Duration::from_millis(if cancelled { 2000 } else { 100 }),
            )
            .unwrap_err();
            // Release the synthetic writer even if a later assertion fails.
            drop(release);
            assert!(started.elapsed() < Duration::from_secs(2));
            assert!(error.contains(if cancelled { "cancelled" } else { "timed out" }));
        }
    }

    #[test]
    fn worker_request_reports_broken_pipe() {
        let (release, blocked) = std::sync::mpsc::channel();
        drop(release);
        let error = write_worker_request(
            BlockedWriter(blocked, None),
            b"{}\n".to_vec(),
            &AtomicBool::new(false),
            Instant::now() + Duration::from_secs(2),
        )
        .unwrap_err();
        assert_eq!(
            error,
            std::io::Error::from(std::io::ErrorKind::BrokenPipe).to_string()
        );
    }
    fn preview(state: &AppState) -> String {
        let plan = crate::operation_plan_build(state, 1, "Synthetic review".into(), None).unwrap();
        let report = crate::risk_report_build(state, plan.clone(), None).unwrap();
        let (id, _) = state.plan_jobs.create_running(1, "Synthetic review".into());
        state.plan_jobs.complete(&id, plan, report);
        id
    }
    #[test]
    fn unavailable_model_preserves_facts_and_bounds_retained_jobs() {
        let state = AppState::memory().unwrap();
        let preview = preview(&state);
        for _ in 0..23 {
            let id = decision_start(&state, preview.clone()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            let result = loop {
                let status = decision_status(&state, id.clone()).unwrap();
                if status.state != "running" {
                    break status;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            };
            let assessment = result.assessment.unwrap();
            assert_eq!(assessment.state, "unavailable");
            assert!(!assessment.facts.is_empty());
            assert_ne!(
                assessment.next_action,
                hangar_intelligence::NextAction::ReviewReversiblePlan
            );
        }
        assert_eq!(state.decision_jobs.records.lock().unwrap().len(), 20);
    }
    #[test]
    fn cancellation_expiry_and_busy_admission_do_not_affect_preview() {
        let state = AppState::memory().unwrap();
        let preview = preview(&state);
        state.decision_jobs.busy.store(true, Ordering::Release);
        assert!(decision_start(&state, preview.clone())
            .unwrap_err()
            .contains("Another local analysis"));
        let cancel = Arc::new(AtomicBool::new(false));
        state.decision_jobs.records.lock().unwrap().insert(
            1,
            Record {
                status: DecisionJobStatus {
                    job_id: "decision-1".into(),
                    state: "running".into(),
                    assessment: None,
                },
                cancel: cancel.clone(),
                created: Instant::now(),
            },
        );
        decision_cancel(&state, "decision-1".into()).unwrap();
        assert!(cancel.load(Ordering::Acquire));
        assert_eq!(
            decision_status(&state, "decision-1".into()).unwrap().state,
            "cancelling"
        );
        // An Instant can't go back before the PC started: just after a restart there is
        // no "five minutes ago" to build, so this last check waits for a later run.
        let Some(old) = Instant::now().checked_sub(Duration::from_secs(301)) else {
            eprintln!("skipped the expiry check: the PC started less than 5 minutes ago");
            return;
        };
        state
            .decision_jobs
            .records
            .lock()
            .unwrap()
            .get_mut(&1)
            .unwrap()
            .created = old;
        assert!(decision_status(&state, "decision-1".into()).is_err());
        assert_eq!(state.plan_jobs.status(&preview).unwrap().state, "completed");
    }
}
