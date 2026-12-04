//! Cooperative progress reporting and cancellation for the two long disk engines.
//!
//! Both `create_backup` and `quarantine` walk a list of concrete files one at a
//! time. For a large project that walk can run for minutes, and until now it was
//! completely silent: the caller got one summary at the end and had no way to
//! stop. This module gives the caller a place to watch from and a way to ask the
//! engine to stop, without moving either engine off its synchronous, journal-first
//! shape.
//!
//! Cancellation is **cooperative and boundary-only**. Neither engine is ever
//! interrupted part-way through a single file: the flag is read at the top of an
//! item, before anything is written for it, so a stopped run leaves exactly the
//! state a run that ended one item earlier would have left.
//!
//! The Review & clean delete check reports here too while it lists and reads
//! the folders the scan keeps as one item (`List`, `Check`, `Recheck`). Those
//! phases only read: a stopped check changes nothing and records nothing.

/// Which engine is reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationPhase {
    /// Copying and verifying into a backup destination. Sources are untouched.
    Backup,
    /// Moving verified items into the recovery holding area.
    Move,
    /// Review & clean: deleting reviewed files in place ("Back up, then
    /// delete" after its backup, or "Delete permanently, no backup").
    Delete,
    /// Review & clean: handing reviewed items to the Windows Recycle Bin.
    Recycle,
    /// Review & clean › Delete check: listing a ticked folder the scan keeps
    /// as one item (node_modules and the like). Reads names and sizes only.
    List,
    /// Review & clean › Delete check: reading each file found there once
    /// (identity, size, time and BLAKE3). Reads only.
    Check,
    /// Review & clean › Delete check: reading every file of the list again,
    /// to make sure it is still exactly what was read. Reads only.
    Recheck,
}

impl MutationPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            MutationPhase::Backup => "backup",
            MutationPhase::Move => "move",
            MutationPhase::Delete => "delete",
            MutationPhase::Recycle => "recycle",
            MutationPhase::List => "listing",
            MutationPhase::Check => "checking",
            MutationPhase::Recheck => "rechecking",
        }
    }
}

/// One report, emitted just before an item is handled and once more when the
/// last item is done. `done_*` count work already finished, so a report with
/// `done_items == total_items` means the walk is over.
#[derive(Debug, Clone)]
pub struct MutationStep {
    pub phase: MutationPhase,
    pub done_items: u64,
    pub total_items: u64,
    pub done_bytes: u64,
    pub total_bytes: u64,
    /// The item this step is about, as display text (project-relative).
    pub current: String,
}

/// Where an engine reports to, and where it asks whether to keep going.
///
/// Implementations are called from the engine's own thread between items, so
/// `step` must be cheap and must not block on the caller.
pub trait MutationWatcher: Send + Sync {
    /// Called before each item, and once after the last one.
    fn step(&self, step: &MutationStep);

    /// Read at the top of every item. Returning true stops the engine at that
    /// boundary; it never interrupts a file already being written.
    fn cancelled(&self) -> bool {
        false
    }
}

/// The watcher for callers that want neither progress nor cancellation — tests,
/// the connected-app surface, and the fixture path all use this.
#[derive(Debug, Clone, Copy, Default)]
pub struct SilentWatcher;

impl MutationWatcher for SilentWatcher {
    fn step(&self, _step: &MutationStep) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_names_match_the_progress_contract() {
        let names: Vec<&str> = [
            MutationPhase::Backup,
            MutationPhase::Move,
            MutationPhase::Delete,
            MutationPhase::Recycle,
            MutationPhase::List,
            MutationPhase::Check,
            MutationPhase::Recheck,
        ]
        .into_iter()
        .map(MutationPhase::as_str)
        .collect();
        assert_eq!(
            names,
            [
                "backup",
                "move",
                "delete",
                "recycle",
                "listing",
                "checking",
                "rechecking"
            ]
        );
    }
}
