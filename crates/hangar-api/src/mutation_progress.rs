//! The live view of a running backup, move, delete or delete check, and the
//! stop switch for it.
//!
//! These are the commands that can hold the disk for minutes. They run on a
//! blocking worker (`run_blocking`), so the UI thread is free — it just had
//! nothing to ask. This store is what it asks: each run publishes a snapshot
//! between items, `mutation_progress_status` reads it, and
//! `mutation_cancel_current` sets the stop switch the run reads at the same
//! boundary.
//!
//! One slot on screen, but not always one run. A backup, a move or a delete
//! holds the file-action lock for writing, so none of them overlaps anything.
//! A delete check that lists ticked folders holds it only for reading while it
//! lists, so two checks can overlap for a moment: one waits for the lock to
//! record its list while the next one starts. The slot shows the run that
//! reported last (a run that starts shows at once). Each run has its own stop
//! switch, numbered with it, so Stop reaches the run on screen, and another
//! run starting or ending never clears it or that run's line.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hangar_core::MutationProgress;
use hangar_mutation::{MutationStep, MutationWatcher};

#[derive(Debug, Clone, Default)]
pub struct MutationProgressStore {
    slot: Arc<Mutex<Option<Shown>>>,
    /// The last run's number: each run gets the next one.
    runs: Arc<AtomicU64>,
}

/// The run on screen: which one, where it is, and its own stop switch.
#[derive(Debug)]
struct Shown {
    run: u64,
    progress: MutationProgress,
    cancel: Arc<AtomicBool>,
}

impl MutationProgressStore {
    /// Start a new run and show it. Its stop switch is its own and starts off:
    /// a stop asked for during another run never aborts this one, and this
    /// one starting never undoes a stop asked for another.
    pub fn begin(&self, phase: &'static str, total_items: u64) -> MutationRunWatcher {
        let run = self.runs.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = Arc::new(AtomicBool::new(false));
        *self.slot.lock().expect("mutation progress mutex poisoned") = Some(Shown {
            run,
            progress: MutationProgress {
                phase: phase.to_string(),
                done_items: 0,
                total_items,
                done_bytes: 0,
                total_bytes: 0,
                current: String::new(),
                cancelling: false,
            },
            cancel: Arc::clone(&cancel),
        });
        MutationRunWatcher {
            slot: Arc::clone(&self.slot),
            run,
            cancel,
        }
    }

    /// Clear the slot when a backup, move or delete ends, however it ended.
    /// They hold the file-action lock for writing, so no other run is
    /// listing meanwhile; one waiting for the lock shows again at its next
    /// report.
    pub fn finish(&self) {
        *self.slot.lock().expect("mutation progress mutex poisoned") = None;
    }

    pub fn snapshot(&self) -> Option<MutationProgress> {
        self.slot
            .lock()
            .expect("mutation progress mutex poisoned")
            .as_ref()
            .map(|shown| shown.progress.clone())
    }

    /// Ask the run on screen to stop at its next item boundary. Reflected in
    /// the snapshot immediately so the button can report the request before
    /// the run has finished the file it is on. Nothing runs on screen:
    /// nothing to stop.
    pub fn request_cancel(&self) {
        if let Some(shown) = self
            .slot
            .lock()
            .expect("mutation progress mutex poisoned")
            .as_mut()
        {
            shown.cancel.store(true, Ordering::SeqCst);
            shown.progress.cancelling = true;
        }
    }
}

/// The handle one run reports through. Callers release the slot explicitly with
/// `finish`, but dropping the handle releases it too, so an early return or a
/// panic inside an engine can never leave a progress bar claiming a backup is
/// still running when nothing is. A handle only ever clears its own run.
pub struct MutationRunWatcher {
    slot: Arc<Mutex<Option<Shown>>>,
    run: u64,
    cancel: Arc<AtomicBool>,
}

impl Drop for MutationRunWatcher {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            if slot.as_ref().is_some_and(|shown| shown.run == self.run) {
                *slot = None;
            }
        }
    }
}

impl MutationWatcher for MutationRunWatcher {
    /// Shows where this run is: the run on screen is the one that reported
    /// last, with its own stop switch.
    fn step(&self, step: &MutationStep) {
        let mut slot = self.slot.lock().expect("mutation progress mutex poisoned");
        *slot = Some(Shown {
            run: self.run,
            progress: MutationProgress {
                phase: step.phase.as_str().to_string(),
                done_items: step.done_items,
                total_items: step.total_items,
                done_bytes: step.done_bytes,
                total_bytes: step.total_bytes,
                current: step.current.clone(),
                cancelling: self.cancel.load(Ordering::SeqCst),
            },
            cancel: Arc::clone(&self.cancel),
        });
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hangar_mutation::MutationPhase;

    fn listing(files: u64) -> MutationStep {
        MutationStep {
            phase: MutationPhase::List,
            done_items: files,
            total_items: 0,
            done_bytes: 0,
            total_bytes: 0,
            current: "node_modules".to_string(),
        }
    }

    #[test]
    fn publishes_each_step_and_clears_when_the_run_ends() {
        let store = MutationProgressStore::default();
        let watcher = store.begin("backup", 3);
        assert_eq!(store.snapshot().unwrap().total_items, 3);

        watcher.step(&MutationStep {
            phase: MutationPhase::Backup,
            done_items: 1,
            total_items: 3,
            done_bytes: 40,
            total_bytes: 120,
            current: "src/main.rs".to_string(),
        });
        let seen = store.snapshot().unwrap();
        assert_eq!(seen.done_items, 1);
        assert_eq!(seen.current, "src/main.rs");
        assert!(!seen.cancelling);

        store.finish();
        assert!(store.snapshot().is_none());
    }

    #[test]
    fn a_stop_is_visible_before_the_engine_reaches_the_next_item() {
        let store = MutationProgressStore::default();
        let watcher = store.begin("move", 2);
        assert!(!watcher.cancelled());

        store.request_cancel();
        assert!(watcher.cancelled());
        assert!(store.snapshot().unwrap().cancelling);
    }

    #[test]
    fn dropping_the_handle_releases_the_slot_even_if_nobody_called_finish() {
        // An early return or a panic inside an engine must not leave a bar that
        // says a backup is running forever.
        let store = MutationProgressStore::default();
        {
            let _watcher = store.begin("backup", 5);
            assert!(store.snapshot().is_some());
        }
        assert!(store.snapshot().is_none());
    }

    #[test]
    fn a_stop_asked_for_during_one_run_never_leaks_into_the_next() {
        let store = MutationProgressStore::default();
        let first = store.begin("backup", 1);
        store.request_cancel();
        assert!(first.cancelled());
        store.finish();

        let second = store.begin("move", 1);
        assert!(!second.cancelled(), "a new run must start uncancelled");
        assert!(!store.snapshot().unwrap().cancelling);
    }

    /// Adversarial review of 26 Sep 2026: two delete checks that list ticked
    /// folders can overlap for a moment (one waits for the lock to record its
    /// list while the next one starts). With one shared switch, the second
    /// one's start or end undid a Stop pressed for the first.
    #[test]
    fn another_run_starting_or_ending_never_undoes_a_stop() {
        let store = MutationProgressStore::default();
        let first = store.begin("listing", 0);
        store.request_cancel();
        let second = store.begin("listing", 0);
        assert!(first.cancelled(), "another run's start undid the Stop");
        assert!(!second.cancelled(), "a new run starts unpressed");
        assert!(
            !store.snapshot().unwrap().cancelling,
            "the new run is on screen"
        );
        drop(second);
        assert!(first.cancelled(), "another run's end undid the Stop");
    }

    /// Stop reaches the run on screen (the one that reported last), and only
    /// that one; a run that ends never clears another run's line.
    #[test]
    fn a_stop_reaches_the_run_on_screen_and_only_that_one() {
        let store = MutationProgressStore::default();
        let older = store.begin("listing", 0);
        let newer = store.begin("checking", 5);
        store.request_cancel();
        assert!(newer.cancelled());
        assert!(!older.cancelled(), "a Stop for the run on screen only");

        // The older run reports again: it is on screen now, and not stopped.
        older.step(&listing(7));
        let shown = store.snapshot().unwrap();
        assert_eq!(
            (shown.phase.as_str(), shown.done_items, shown.cancelling),
            ("listing", 7, false)
        );
        drop(newer);
        assert_eq!(
            store.snapshot().map(|shown| shown.done_items),
            Some(7),
            "another run's end never clears the line on screen"
        );
        store.request_cancel();
        assert!(older.cancelled());
        // The stopped run reports again: it says so.
        let stopped = store.begin("checking", 1);
        drop(stopped);
        older.step(&listing(8));
        assert!(store.snapshot().unwrap().cancelling);
    }
}
