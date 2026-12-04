use hangar_jobs::{JobStore, RunningJobAdmission};

#[test]
fn late_stop_preserves_every_final_result_and_releases_the_project() {
    for result in ["completed", "partial", "cancelled", "failed"] {
        let jobs = JobStore::default();
        let id = jobs.create_running_for_roots("Scanning.", vec![42], vec![]);
        match result {
            "completed" => jobs.complete(&id, 14, 3),
            "partial" => jobs.complete_partial(&id, 14, 3, "Only part was scanned."),
            "cancelled" => jobs.cancel(&id, 14, 3),
            "failed" => jobs.fail(&id, "Folder unavailable."),
            _ => unreachable!(),
        }
        let final_status = jobs.status(&id).unwrap();
        jobs.request_cancel(&id);
        assert_eq!(jobs.status(&id).unwrap(), final_status);
        assert!(!jobs.has_any_running_job());
        assert!(matches!(
            jobs.admit_running_for_roots_with_estimate("Scanning again.", vec![42], vec![], None),
            RunningJobAdmission::Created(_)
        ));
    }
}

#[test]
fn stop_for_an_unknown_job_leaves_the_running_list_empty() {
    let jobs = JobStore::default();
    jobs.request_cancel("expired-scan");
    assert!(jobs.status("expired-scan").is_none());
    assert!(!jobs.has_any_running_job());
}

#[test]
fn repeating_a_stop_keeps_the_original_request() {
    let jobs = JobStore::default();
    let stopping = jobs.create_running_for_roots("Scanning.", vec![42], vec![]);
    jobs.request_cancel(&stopping);
    assert!(jobs.is_cancelled(&stopping));
    let first_stop = jobs.status(&stopping).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(10));
    jobs.request_cancel(&stopping);
    assert_eq!(jobs.status(&stopping).unwrap(), first_stop);
}

#[test]
fn stopping_job_keeps_its_root_until_the_worker_finishes() {
    let jobs = JobStore::default();
    let stopping = jobs.create_running_for_roots("Scanning.", vec![42], vec![]);
    jobs.request_cancel(&stopping);
    // Make its timestamp strictly older than the newly finished jobs.
    std::thread::sleep(std::time::Duration::from_millis(10));
    for _ in 0..45 {
        let finished = jobs.create_running("Scanning another folder.");
        jobs.complete(&finished, 1, 0);
    }
    assert_eq!(jobs.running_job_id_for_root(42), Some(stopping.clone()));
    jobs.cancel(&stopping, 7, 1);
    assert!(!jobs.has_running_job_for_root(42));
}
