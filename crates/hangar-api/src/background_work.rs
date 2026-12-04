//! The threads an [`AppState`](crate::AppState) starts and leaves running on their own:
//! scans and the database opener. Each is kept here with its `JoinHandle`, so the process can
//! stop them and wait for them, within a bound, before it exits. A thread still using the
//! encrypted database while the process tears itself down can crash it after its work is done.
//!
//! Nothing here changes how the work runs: scans still run detached. Only
//! [`BackgroundWork::shutdown`] stops anything, and it never waits past its bound.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use hangar_jobs::JobStore;

/// How often a bounded wait checks whether the threads it waits for have ended.
const JOIN_POLL: Duration = Duration::from_millis(10);

struct Worker {
    /// The scan job this thread runs, cancelled on shutdown while it is still running.
    scan_job: Option<String>,
    /// A switch that stops a thread that isn't a scan job (Explorer's measurements).
    stop: Option<Arc<AtomicBool>>,
    handle: JoinHandle<()>,
}

#[derive(Default)]
pub(crate) struct BackgroundWork {
    workers: Mutex<Vec<Worker>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_terminal(state: &str) -> bool {
    matches!(state, "completed" | "failed" | "partial" | "cancelled")
}

impl BackgroundWork {
    /// Keep `handle` so shutdown can wait for it. Threads that already ended are let go.
    pub(crate) fn track(&self, scan_job: Option<String>, handle: JoinHandle<()>) {
        let mut workers = lock(&self.workers);
        workers.retain(|worker| !worker.handle.is_finished());
        workers.push(Worker {
            scan_job,
            stop: None,
            handle,
        });
    }

    /// Keep `handle`, stopped through `stop` on shutdown.
    pub(crate) fn track_with_stop(&self, stop: Arc<AtomicBool>, handle: JoinHandle<()>) {
        let mut workers = lock(&self.workers);
        workers.retain(|worker| !worker.handle.is_finished());
        workers.push(Worker {
            scan_job: None,
            stop: Some(stop),
            handle,
        });
    }

    /// Wait, at most `wait`, for every kept thread to end. Returns how many are still
    /// running; those stay kept, detached as before, so a later wait can try again.
    pub(crate) fn wait(&self, wait: Duration) -> usize {
        let deadline = Instant::now() + wait;
        // Not holding the list while waiting: a thread that ends may start another.
        let workers = std::mem::take(&mut *lock(&self.workers));
        let mut running = Vec::new();
        for worker in workers {
            while !worker.handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(JOIN_POLL);
            }
            if worker.handle.is_finished() {
                let _ = worker.handle.join();
            } else {
                running.push(worker);
            }
        }
        let left = running.len();
        lock(&self.workers).extend(running);
        left
    }

    /// Stop the kept threads and wait, at most `wait`, for them to end: running scans are
    /// cancelled as if the person pressed Stop (what they already read is kept). Returns how
    /// many are still running when the wait ends. Safe to call more than once.
    pub(crate) fn shutdown(&self, jobs: &JobStore, wait: Duration) -> usize {
        for worker in lock(&self.workers).iter() {
            if let Some(stop) = &worker.stop {
                stop.store(true, Ordering::Relaxed);
            }
            let Some(job_id) = worker.scan_job.as_deref() else {
                continue;
            };
            if worker.handle.is_finished() {
                continue;
            }
            let running = jobs
                .status(job_id)
                .is_some_and(|status| !is_terminal(&status.state));
            if running {
                jobs.request_cancel(job_id);
            }
        }
        self.wait(wait)
    }
}

/// How long letting go of the last state waits for its stoppable threads.
const DROP_WAIT: Duration = Duration::from_secs(10);

/// A state let go without [`BackgroundWork::shutdown`] (a test, an early error path)
/// still stops the threads that have a stop switch, and waits a bounded time for them:
/// the opener goes on writing after `ready` (the HTML-links pass), and a thread inside
/// the encrypted database while the process exits can crash it. Scans keep running
/// detached, as before.
impl Drop for BackgroundWork {
    fn drop(&mut self) {
        let deadline = Instant::now() + DROP_WAIT;
        for worker in std::mem::take(&mut *lock(&self.workers)) {
            let Some(stop) = &worker.stop else {
                continue;
            };
            stop.store(true, Ordering::Relaxed);
            while !worker.handle.is_finished() && Instant::now() < deadline {
                std::thread::sleep(JOIN_POLL);
            }
            if worker.handle.is_finished() {
                let _ = worker.handle.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn shutdown_cancels_a_running_scan_and_waits_for_its_thread() {
        let work = BackgroundWork::default();
        let jobs = JobStore::default();
        let job = jobs.create_running("Counting files…");
        let cancel = jobs.cancel_token(&job);
        let worker_jobs = jobs.clone();
        let worker_job = job.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let worker_ended = Arc::clone(&ended);
        let handle = std::thread::spawn(move || {
            while !cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            worker_jobs.cancel(&worker_job, 0, 0);
            worker_ended.store(true, Ordering::SeqCst);
        });
        work.track(Some(job.clone()), handle);

        assert_eq!(work.shutdown(&jobs, Duration::from_secs(30)), 0);
        assert!(ended.load(Ordering::SeqCst));
        assert_eq!(jobs.status(&job).unwrap().state, "cancelled");
    }

    #[test]
    fn shutdown_leaves_a_finished_scans_status_alone() {
        let work = BackgroundWork::default();
        let jobs = JobStore::default();
        let job = jobs.create_running("Counting files…");
        jobs.complete(&job, 1, 0);
        let (release, released) = std::sync::mpsc::channel::<()>();
        // The scan said it completed but its thread is still finishing.
        let handle = std::thread::spawn(move || {
            let _ = released.recv();
        });
        work.track(Some(job.clone()), handle);
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = release.send(());
        });

        assert_eq!(work.shutdown(&jobs, Duration::from_secs(30)), 0);
        releaser.join().unwrap();
        assert_eq!(jobs.status(&job).unwrap().state, "completed");
    }

    #[test]
    fn letting_go_stops_a_stoppable_thread_and_waits_for_it() {
        let work = BackgroundWork::default();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let ended = Arc::new(AtomicBool::new(false));
        let worker_ended = Arc::clone(&ended);
        work.track_with_stop(
            stop,
            std::thread::spawn(move || {
                while !stopped.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::thread::sleep(Duration::from_millis(50));
                worker_ended.store(true, Ordering::SeqCst);
            }),
        );
        drop(work);
        assert!(ended.load(Ordering::SeqCst));
    }

    #[test]
    fn the_wait_is_bounded_and_a_stuck_thread_stays_kept() {
        let work = BackgroundWork::default();
        let jobs = JobStore::default();
        let (release, released) = std::sync::mpsc::channel::<()>();
        work.track(
            None,
            std::thread::spawn(move || {
                let _ = released.recv();
            }),
        );
        let started = Instant::now();
        assert_eq!(work.shutdown(&jobs, Duration::from_millis(100)), 1);
        assert!(started.elapsed() < Duration::from_secs(10));
        release.send(()).unwrap();
        assert_eq!(work.wait(Duration::from_secs(30)), 0);
    }
}
