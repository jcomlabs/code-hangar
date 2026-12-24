//! Mutation journal schema.
//!
//! These tables are created only when the `mutation` feature is active; the
//! strict core lane never calls this, so a core-only build has no journal. The
//! journal records intended operations and per-item moves so an interrupted
//! mutation can be recovered (resumed or rolled back) on next launch.

use rusqlite::Connection;
use thiserror::Error;

#[derive(Debug, Error)]
#[error("mutation journal schema error: {0}")]
pub struct JournalError(#[from] rusqlite::Error);

const JOURNAL_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS operation (
  id INTEGER PRIMARY KEY,
  kind TEXT NOT NULL,
  status TEXT NOT NULL,
  plan_json TEXT NOT NULL,
  target_node_id INTEGER,
  target_fingerprint TEXT,
  backup_id INTEGER,
  recovered_bytes INTEGER,
  created_at TEXT NOT NULL,
  started_at TEXT,
  finished_at TEXT,
  error TEXT
);

CREATE TABLE IF NOT EXISTS operation_item (
  id INTEGER PRIMARY KEY,
  operation_id INTEGER NOT NULL REFERENCES operation(id) ON DELETE CASCADE,
  node_id INTEGER,
  action TEXT NOT NULL,          -- move | copy_delete | delete | copy | noop
  from_path TEXT,
  to_path TEXT,
  bytes INTEGER,
  checksum_before TEXT,
  checksum_after TEXT,
  expected_volume_id TEXT,
  expected_file_id TEXT,
  expected_blake3 TEXT,
  expected_modified_unix_seconds INTEGER,
  result_volume_id TEXT,
  result_file_id TEXT,
  result_blake3 TEXT,
  result_modified_unix_seconds INTEGER,
  status TEXT NOT NULL           -- pending | done | failed | skipped | rolled_back
);
CREATE INDEX IF NOT EXISTS idx_opitem_op ON operation_item(operation_id, status);
-- A restore reads the folders its move removed (action = 'remove_dir') once
-- per restored entry; this keeps that read to the operation's folder rows
-- instead of every row of a large move.
CREATE INDEX IF NOT EXISTS idx_opitem_op_action ON operation_item(operation_id, action, status);
-- A restore (and a rollback) looks up, for each folder above the file it puts
-- back, the latest move that removed a folder at exactly that path, whichever
-- operation it was: one point read per folder level.
CREATE INDEX IF NOT EXISTS idx_opitem_remove_dir_path ON operation_item(from_path) WHERE action = 'remove_dir';

CREATE TABLE IF NOT EXISTS backup (
  id INTEGER PRIMARY KEY,
  level TEXT NOT NULL,
  destination TEXT NOT NULL,
  manifest_path TEXT NOT NULL,
  total_bytes INTEGER,
  verified INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS quarantine_entry (
  id INTEGER PRIMARY KEY,
  operation_id INTEGER REFERENCES operation(id),
  original_path TEXT NOT NULL,
  quarantine_path TEXT NOT NULL,
  size INTEGER,
  file_count INTEGER,
  risk_level TEXT,
  backup_id INTEGER REFERENCES backup(id),
  space_recovered INTEGER NOT NULL DEFAULT 0,
  scheduled_delete_at TEXT,
  status TEXT NOT NULL,          -- quarantined | restored | restore_content_mismatch | permanently_deleted
  manifest_json TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS object_archive (
  id INTEGER PRIMARY KEY,
  backup_id INTEGER NOT NULL REFERENCES backup(id),
  quarantine_entry_id INTEGER REFERENCES quarantine_entry(id),
  removal_group_id TEXT,
  original_path TEXT NOT NULL,
  held_path TEXT,
  held_volume_id TEXT,
  held_file_id TEXT,
  held_bytes INTEGER,
  held_modified_unix_seconds INTEGER,
  held_content_blake3 TEXT,
  archive_path TEXT NOT NULL,
  source_volume_id TEXT NOT NULL,
  source_file_id TEXT NOT NULL,
  source_bytes INTEGER NOT NULL,
  source_modified_unix_seconds INTEGER,
  source_content_blake3 TEXT NOT NULL,
  archive_volume_id TEXT NOT NULL,
  archive_file_id TEXT NOT NULL,
  archive_bytes INTEGER NOT NULL,
  archive_modified_unix_seconds INTEGER,
  archive_blake3 TEXT NOT NULL,
  raw_backup_blake3 TEXT NOT NULL,
  semantic_blake3 TEXT NOT NULL,
  roundtrip_blake3 TEXT NOT NULL,
  stream_count INTEGER NOT NULL,
  security_stream_present INTEGER NOT NULL,
  cleanup_complete INTEGER NOT NULL,
  proof_schema TEXT NOT NULL,
  status TEXT NOT NULL,
  blocked_reason TEXT,
  verified_at TEXT,
  UNIQUE(backup_id, original_path)
);
CREATE INDEX IF NOT EXISTS idx_object_archive_backup ON object_archive(backup_id, status);
CREATE UNIQUE INDEX IF NOT EXISTS idx_object_archive_path_nocase
  ON object_archive(archive_path COLLATE NOCASE);
CREATE UNIQUE INDEX IF NOT EXISTS idx_object_archive_legacy_source_nocase
  ON object_archive(backup_id, original_path COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS object_archive_event (
  id INTEGER PRIMARY KEY,
  archive_id INTEGER REFERENCES object_archive(id),
  operation_id INTEGER REFERENCES operation(id),
  kind TEXT NOT NULL,
  status TEXT NOT NULL,
  reason_code TEXT,
  message TEXT,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS elevation_capability (
  id INTEGER PRIMARY KEY,
  operation_id INTEGER NOT NULL REFERENCES operation(id),
  request_digest TEXT NOT NULL,
  transport_nonce TEXT,
  nonce_digest TEXT NOT NULL,
  helper_image_sha256 TEXT,
  status TEXT NOT NULL,
  issued_at TEXT NOT NULL,
  finished_at TEXT,
  consumed_at TEXT,
  error TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_elevation_capability_nonce
  ON elevation_capability(nonce_digest);
CREATE UNIQUE INDEX IF NOT EXISTS idx_elevation_capability_request
  ON elevation_capability(request_digest);
CREATE TABLE IF NOT EXISTS archive_cleanup (
  id INTEGER PRIMARY KEY,
  archive_id INTEGER REFERENCES object_archive(id),
  operation_id INTEGER REFERENCES operation(id),
  scratch_path TEXT NOT NULL,
  expected_volume_id TEXT,
  expected_file_id TEXT,
  status TEXT NOT NULL,
  created_at TEXT NOT NULL,
  finished_at TEXT,
  error TEXT
);

CREATE TABLE IF NOT EXISTS permanent_delete_batch (
  id INTEGER PRIMARY KEY,
  public_id TEXT,
  operation_id INTEGER NOT NULL REFERENCES operation(id),
  preview_id TEXT NOT NULL,
  preview_digest TEXT NOT NULL,
  selected_groups_json TEXT NOT NULL,
  requested_count INTEGER NOT NULL,
  eligible_count INTEGER NOT NULL DEFAULT 0,
  removed_count INTEGER NOT NULL DEFAULT 0,
  blocked_count INTEGER NOT NULL DEFAULT 0,
  failed_count INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL,
  created_at TEXT NOT NULL,
  finished_at TEXT,
  error TEXT
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_permanent_delete_batch_public_id
  ON permanent_delete_batch(public_id) WHERE public_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS permanent_delete_batch_item (
  id INTEGER PRIMARY KEY,
  batch_id INTEGER NOT NULL REFERENCES permanent_delete_batch(id),
  operation_item_id INTEGER NOT NULL REFERENCES operation_item(id),
  quarantine_entry_id INTEGER NOT NULL REFERENCES quarantine_entry(id),
  archive_id INTEGER REFERENCES object_archive(id),
  removal_group_id TEXT NOT NULL,
  topology_group_id TEXT NOT NULL,
  held_path TEXT NOT NULL,
  expected_volume_id TEXT NOT NULL,
  expected_file_id TEXT NOT NULL,
  expected_bytes INTEGER NOT NULL,
  expected_modified_unix_seconds INTEGER,
  expected_content_blake3 TEXT NOT NULL,
  logical_bytes INTEGER NOT NULL,
  allocated_bytes INTEGER,
  elevation_capability_id INTEGER REFERENCES elevation_capability(id),
  capability_index INTEGER,
  archive_partial_path TEXT,
  archive_initial_volume_id TEXT,
  archive_initial_file_id TEXT,
  archive_initial_bytes INTEGER,
  archive_initial_modified_unix_seconds INTEGER,
  archive_final_path TEXT,
  archive_proof_volume_id TEXT,
  archive_proof_file_id TEXT,
  archive_proof_bytes INTEGER,
  archive_proof_modified_unix_seconds INTEGER,
  archive_proof_blake3 TEXT,
  archive_raw_backup_blake3 TEXT,
  archive_semantic_blake3 TEXT,
  archive_roundtrip_blake3 TEXT,
  archive_stream_count INTEGER,
  archive_security_stream_present INTEGER,
  archive_cleanup_complete INTEGER,
  archive_proof_schema TEXT,
  phase TEXT NOT NULL,
  status TEXT NOT NULL,
  reason_code TEXT,
  message TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE(batch_id, quarantine_entry_id),
  UNIQUE(batch_id, operation_item_id)
);
CREATE INDEX IF NOT EXISTS idx_permanent_delete_batch_item_recovery
  ON permanent_delete_batch_item(batch_id, status, phase);

CREATE TABLE IF NOT EXISTS final_disposition_guardian (
  id INTEGER PRIMARY KEY,
  batch_item_id INTEGER NOT NULL UNIQUE
    REFERENCES permanent_delete_batch_item(id) ON DELETE CASCADE,
  operation_id INTEGER NOT NULL REFERENCES operation(id),
  nonce_digest TEXT NOT NULL UNIQUE,
  guardian_pid INTEGER NOT NULL CHECK(guardian_pid > 0),
  guardian_started_100ns INTEGER NOT NULL CHECK(guardian_started_100ns > 0),
  guardian_image_sha256 TEXT NOT NULL,
  expected_volume_id TEXT NOT NULL,
  expected_file_id TEXT NOT NULL,
  expected_bytes INTEGER NOT NULL CHECK(expected_bytes >= 0),
  expected_modified_unix_seconds INTEGER NOT NULL,
  receipt_path TEXT,
  receipt_volume_id TEXT,
  receipt_file_id TEXT,
  receipt_key_dpapi TEXT,
  receipt_cleanup_complete INTEGER NOT NULL DEFAULT 0
    CHECK(receipt_cleanup_complete IN (0, 1)),
  state TEXT NOT NULL CHECK(state IN (
    'handle_bound', 'arm_authorized_unproved', 'armed_unproved',
    'final_profile_proved_held', 'close_authorized',
    'guardian_handle_closed', 'parent_handle_closed',
    'cancelled_safe', 'cancellation_pending_retained'
  )),
  disposition_mode TEXT CHECK(
    disposition_mode IS NULL OR disposition_mode IN ('extendedOnClose', 'legacy')
  ),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  error TEXT
);
CREATE INDEX IF NOT EXISTS idx_final_disposition_guardian_recovery
  ON final_disposition_guardian(state, operation_id);

CREATE TABLE IF NOT EXISTS permanent_delete_preview (
  preview_id TEXT PRIMARY KEY,
  preview_digest TEXT NOT NULL,
  scope_json TEXT NOT NULL,
  entry_ids_json TEXT NOT NULL,
  topology_groups_json TEXT NOT NULL,
  target_count INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  consumed_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_permanent_delete_preview_expiry
  ON permanent_delete_preview(expires_at, consumed_at);

CREATE TABLE IF NOT EXISTS permanent_delete_preview_item (
  preview_id TEXT NOT NULL REFERENCES permanent_delete_preview(preview_id) ON DELETE CASCADE,
  quarantine_entry_id INTEGER NOT NULL REFERENCES quarantine_entry(id),
  removal_group_id TEXT NOT NULL,
  topology_group_id TEXT NOT NULL,
  ordinal INTEGER NOT NULL,
  eligibility TEXT NOT NULL,
  reason TEXT,
  PRIMARY KEY(preview_id, quarantine_entry_id),
  UNIQUE(preview_id, ordinal)
);
CREATE INDEX IF NOT EXISTS idx_permanent_delete_preview_item_group
  ON permanent_delete_preview_item(preview_id, topology_group_id);

CREATE TABLE IF NOT EXISTS mutation_space_effect (
  id INTEGER PRIMARY KEY,
  operation_id INTEGER NOT NULL REFERENCES operation(id),
  operation_item_id INTEGER REFERENCES operation_item(id),
  volume_id TEXT NOT NULL,
  lifecycle_stage TEXT NOT NULL,
  logical_bytes INTEGER,
  allocated_bytes INTEGER,
  free_space_delta_observed INTEGER,
  created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS edit_snapshot (
  id INTEGER PRIMARY KEY,
  node_id INTEGER NOT NULL,
  project_id INTEGER NOT NULL,
  path TEXT NOT NULL,
  backup_id INTEGER NOT NULL REFERENCES backup(id),
  bytes INTEGER NOT NULL,
  blake3_before TEXT NOT NULL,
  blake3_after TEXT,
  origin TEXT NOT NULL,          -- manual | value | ai_suggestion | ai_session | restore
  session_id TEXT,
  status TEXT NOT NULL,          -- prepared | saved
  created_at TEXT NOT NULL,
  restored_at TEXT
);
CREATE INDEX IF NOT EXISTS idx_edit_snapshot_node ON edit_snapshot(node_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_edit_snapshot_created ON edit_snapshot(id DESC);

-- Review & clean, Send to the Recycle Bin: the journaled second name (a hard
-- link in a Code Hangar-owned folder on the same volume) each file gets before
-- its item is handed to the shell. Removed only after the file is proved to be
-- in the person's own Recycle Bin; renamed back when Windows deleted outright.
CREATE TABLE IF NOT EXISTS recycle_safety_link (
  id INTEGER PRIMARY KEY,
  operation_id INTEGER NOT NULL REFERENCES operation(id),
  operation_item_id INTEGER REFERENCES operation_item(id),
  item_seq INTEGER NOT NULL,
  original_path TEXT NOT NULL,
  net_path TEXT NOT NULL,
  volume_serial TEXT NOT NULL,
  file_id TEXT NOT NULL,
  status TEXT NOT NULL CHECK(status IN ('created', 'removed', 'restored')),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  UNIQUE(operation_id, net_path)
);
CREATE INDEX IF NOT EXISTS idx_recycle_safety_link_op
  ON recycle_safety_link(operation_id, item_seq, status);

-- Recovery › Backups › Delete backup…: one row per backup whose delete
-- started. `deleting` while it runs (or after an interruption), `partial`
-- when some copies stayed, `deleted` when every listed file and the list are
-- gone (the backup is then no longer shown).
CREATE TABLE IF NOT EXISTS backup_deletion (
  backup_id INTEGER PRIMARY KEY REFERENCES backup(id),
  status TEXT NOT NULL CHECK(status IN ('deleting', 'partial', 'deleted')),
  started_at TEXT NOT NULL,
  finished_at TEXT,
  deleted_files INTEGER NOT NULL DEFAULT 0,
  kept_files INTEGER NOT NULL DEFAULT 0,
  only_copy_files INTEGER NOT NULL DEFAULT 0,
  acknowledged INTEGER NOT NULL DEFAULT 0
);

-- Settings › Previous versions of project files: one row per clean-up the
-- person asked for. `running` while it deletes (or after an interruption),
-- `done` when every chosen version went, `partial` when some stayed (in use,
-- shared, or their saved copy couldn't be removed). Project files are never
-- touched; only Code Hangar's own saved copies and their records go.
CREATE TABLE IF NOT EXISTS edit_snapshot_cleanup (
  id INTEGER PRIMARY KEY,
  project_id INTEGER,
  older_than TEXT,
  status TEXT NOT NULL CHECK(status IN ('running', 'done', 'partial')),
  started_at TEXT NOT NULL,
  finished_at TEXT,
  removed_versions INTEGER NOT NULL DEFAULT 0,
  removed_bytes INTEGER NOT NULL DEFAULT 0,
  kept_versions INTEGER NOT NULL DEFAULT 0
);
";

/// Idempotently create the mutation journal tables on `conn`.
pub fn ensure_journal_schema(conn: &Connection) -> Result<(), JournalError> {
    conn.execute_batch(JOURNAL_SCHEMA)?;
    // Existing mutation databases predate handle-bound recovery metadata. Add
    // the nullable columns idempotently; legacy rows stay intentionally
    // untrusted and recovery will refuse to mutate them by pathname alone.
    for (column, ty) in [
        ("expected_volume_id", "TEXT"),
        ("expected_file_id", "TEXT"),
        ("expected_blake3", "TEXT"),
        ("expected_modified_unix_seconds", "INTEGER"),
        ("result_volume_id", "TEXT"),
        ("result_file_id", "TEXT"),
        ("result_blake3", "TEXT"),
        ("result_modified_unix_seconds", "INTEGER"),
        // Why a failed item failed, word for word, so Recovery can explain it
        // later. NULL for items that succeeded and for rows written before it.
        ("detail", "TEXT"),
        // Review & clean deletes: why an item stayed (a `KeptReason` name).
        ("reason_code", "TEXT"),
        // Send to the Recycle Bin: the shell call (recycle item) a file
        // belongs to. NULL for every other kind.
        ("item_seq", "INTEGER"),
        // A move's `remove_dir` items: what the folder was before the move
        // removed it (security descriptor, attributes, case-sensitivity), as
        // JSON, so a restore recreates the folder as it was. NULL for every
        // other item and for rows written before it; those folders are
        // recreated as before, inheriting from their parent.
        ("directory_metadata", "TEXT"),
    ] {
        ensure_column(conn, "operation_item", column, ty)?;
    }
    for (column, ty) in [
        ("removal_group_id", "TEXT"),
        ("removal_group_fingerprint", "TEXT"),
    ] {
        ensure_column(conn, "quarantine_entry", column, ty)?;
    }
    for (column, ty) in [
        ("eligible_count", "INTEGER NOT NULL DEFAULT 0"),
        ("removed_count", "INTEGER NOT NULL DEFAULT 0"),
        ("blocked_count", "INTEGER NOT NULL DEFAULT 0"),
        ("failed_count", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "permanent_delete_batch", column, ty)?;
    }
    for (column, ty) in [
        (
            "quarantine_entry_id",
            "INTEGER REFERENCES quarantine_entry(id)",
        ),
        ("removal_group_id", "TEXT"),
        ("held_path", "TEXT"),
        ("held_volume_id", "TEXT"),
        ("held_file_id", "TEXT"),
        ("held_bytes", "INTEGER"),
        ("held_modified_unix_seconds", "INTEGER"),
        ("held_content_blake3", "TEXT"),
    ] {
        ensure_column(conn, "object_archive", column, ty)?;
    }
    ensure_column(conn, "elevation_capability", "consumed_at", "TEXT")?;
    ensure_column(conn, "elevation_capability", "transport_nonce", "TEXT")?;
    for (column, ty) in [
        ("expected_bytes", "INTEGER"),
        ("expected_modified_unix_seconds", "INTEGER"),
        ("receipt_path", "TEXT"),
        ("receipt_volume_id", "TEXT"),
        ("receipt_file_id", "TEXT"),
        ("receipt_key_dpapi", "TEXT"),
        ("receipt_cleanup_complete", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "final_disposition_guardian", column, ty)?;
    }
    for (column, ty) in [
        (
            "elevation_capability_id",
            "INTEGER REFERENCES elevation_capability(id)",
        ),
        ("capability_index", "INTEGER"),
        ("archive_partial_path", "TEXT"),
        ("archive_initial_volume_id", "TEXT"),
        ("archive_initial_file_id", "TEXT"),
        ("archive_initial_bytes", "INTEGER"),
        ("archive_initial_modified_unix_seconds", "INTEGER"),
        ("archive_final_path", "TEXT"),
        ("archive_proof_volume_id", "TEXT"),
        ("archive_proof_file_id", "TEXT"),
        ("archive_proof_bytes", "INTEGER"),
        ("archive_proof_modified_unix_seconds", "INTEGER"),
        ("archive_proof_blake3", "TEXT"),
        ("archive_raw_backup_blake3", "TEXT"),
        ("archive_semantic_blake3", "TEXT"),
        ("archive_roundtrip_blake3", "TEXT"),
        ("archive_stream_count", "INTEGER"),
        ("archive_security_stream_present", "INTEGER"),
        ("archive_cleanup_complete", "INTEGER"),
        ("archive_proof_schema", "TEXT"),
    ] {
        ensure_column(conn, "permanent_delete_batch_item", column, ty)?;
    }
    ensure_column(conn, "permanent_delete_batch", "public_id", "TEXT")?;
    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_object_archive_entry
           ON object_archive(quarantine_entry_id) WHERE quarantine_entry_id IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_object_archive_path_nocase
           ON object_archive(archive_path COLLATE NOCASE);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_object_archive_legacy_source_nocase
           ON object_archive(backup_id, original_path COLLATE NOCASE);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_elevation_capability_nonce
           ON elevation_capability(nonce_digest);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_elevation_capability_request
           ON elevation_capability(request_digest);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_elevation_capability_transport_nonce
           ON elevation_capability(transport_nonce) WHERE transport_nonce IS NOT NULL;
         CREATE UNIQUE INDEX IF NOT EXISTS idx_permanent_delete_batch_public_id
           ON permanent_delete_batch(public_id) WHERE public_id IS NOT NULL;",
    )?;
    Ok(())
}

/// How many journal records, other than the previous version `edit_snapshot_id`,
/// still point at backup `backup_id`: other previous versions, files in a
/// recovery folder, safety archives and past actions. A previous version's
/// saved copy may be deleted only when this is 0.
pub fn backup_other_references(
    conn: &Connection,
    backup_id: i64,
    edit_snapshot_id: i64,
) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT (SELECT COUNT(*) FROM edit_snapshot WHERE backup_id = ?1 AND id <> ?2)
              + (SELECT COUNT(*) FROM quarantine_entry WHERE backup_id = ?1)
              + (SELECT COUNT(*) FROM object_archive WHERE backup_id = ?1)
              + (SELECT COUNT(*) FROM operation WHERE backup_id = ?1)",
        rusqlite::params![backup_id, edit_snapshot_id],
        |row| row.get(0),
    )
}

/// `mutation_space_effect.lifecycle_stage`: why one item changed disk usage.
/// `logical_bytes` on a row is the space that item actually freed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpaceEffectStage {
    /// Recovery's Delete permanently removed a held object.
    HoldingObjectRemoved,
    /// Review & clean "Back up, then delete" deleted a source file in place.
    SourceDeletedAfterBackup,
    /// Review & clean "Delete permanently, no backup" deleted a source file.
    SourceDeletedNoBackup,
    /// Review & clean "Send to the Recycle Bin" sent a file. Nothing is freed
    /// until the Recycle Bin is emptied, so these rows always record 0 bytes.
    SentToRecycleBin,
}

impl SpaceEffectStage {
    pub const ALL: [SpaceEffectStage; 4] = [
        SpaceEffectStage::HoldingObjectRemoved,
        SpaceEffectStage::SourceDeletedAfterBackup,
        SpaceEffectStage::SourceDeletedNoBackup,
        SpaceEffectStage::SentToRecycleBin,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SpaceEffectStage::HoldingObjectRemoved => "holding_object_removed",
            SpaceEffectStage::SourceDeletedAfterBackup => "source_deleted_after_backup",
            SpaceEffectStage::SourceDeletedNoBackup => "source_deleted_no_backup",
            SpaceEffectStage::SentToRecycleBin => "sent_to_recycle_bin",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|stage| stage.as_str() == value)
    }

    /// Whether a completed item of this stage frees space on its drive now.
    pub fn frees_space(self) -> bool {
        !matches!(self, SpaceEffectStage::SentToRecycleBin)
    }
}

/// Record one item's space effect once per (item, stage), inside the caller's
/// transaction. A `SentToRecycleBin` row always records 0 freed bytes. Returns
/// true when a row was written, false when that item already had one.
pub fn record_space_effect(
    conn: &Connection,
    operation_id: i64,
    operation_item_id: i64,
    volume_id: &str,
    stage: SpaceEffectStage,
    freed_logical_bytes: u64,
) -> rusqlite::Result<bool> {
    let freed = if stage.frees_space() {
        i64::try_from(freed_logical_bytes).unwrap_or(i64::MAX)
    } else {
        0
    };
    let written = conn.execute(
        "INSERT INTO mutation_space_effect(
            operation_id, operation_item_id, volume_id, lifecycle_stage,
            logical_bytes, allocated_bytes, free_space_delta_observed, created_at
         ) SELECT ?1, ?2, ?3, ?4, ?5, NULL, NULL, ?6
           WHERE NOT EXISTS (
             SELECT 1 FROM mutation_space_effect
             WHERE operation_item_id = ?2 AND lifecycle_stage = ?4
           )",
        rusqlite::params![
            operation_id,
            operation_item_id,
            volume_id,
            stage.as_str(),
            freed,
            chrono::Utc::now().to_rfc3339(),
        ],
    )?;
    Ok(written == 1)
}

/// How one journal table crosses a "Start over" that keeps Recovery.
///
/// Start over deletes the whole catalog database at the next launch. When the
/// person chooses to keep Recovery, these tables are copied into an encrypted
/// side file first and copied back into the fresh database before anything can
/// use it (`hangar-db`, module `start_over`). Every table the schema above
/// creates has exactly one rule; a test enforces it, so a new journal table
/// cannot silently fall out of the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartOverCarryRule {
    /// The journal table.
    pub table: &'static str,
    /// SQL condition choosing the rows to keep, evaluated against the live
    /// database (write other tables as `main.<table>`). `None` keeps every row.
    pub keep_rows_where: Option<&'static str>,
    /// Columns holding catalog node ids. The wipe deletes the catalog and the
    /// next scan hands the same ids to other files, so the copy clears these
    /// columns instead of letting them name the wrong file. Restore, the
    /// Recovery lists and permanent deletes read paths, never these ids.
    pub cleared_columns: &'static [&'static str],
    /// Catalog ids in columns that can't be empty (`NOT NULL`). The copy sets
    /// them to [`START_OVER_UNLINKED_ID`], an id no catalog row ever has, for
    /// the same reason as `cleared_columns`. The table's owner links each row
    /// again by its recorded path once the file is back in the list.
    pub unlinked_columns: &'static [&'static str],
}

/// The catalog id a kept row carries until it is linked again by path. Catalog
/// ids start at 1, so 0 never names a real file or project.
pub const START_OVER_UNLINKED_ID: i64 = 0;

const fn keep_every_row(table: &'static str) -> StartOverCarryRule {
    StartOverCarryRule {
        table,
        keep_rows_where: None,
        cleared_columns: &[],
        unlinked_columns: &[],
    }
}

/// The Recovery records kept by "Start over" when the person keeps Recovery.
///
/// Previous versions of edited files (`edit_snapshot`) are kept too, with their
/// backups. They are looked up by catalog node and project id, which the next
/// scan hands out again, so the copy unlinks them (`unlinked_columns`) and
/// `hangar-api` links each one again by its recorded path when that file is
/// opened or its project is scanned. Their saved copies stay in the app's data
/// folder (`edit-snapshots`).
pub const START_OVER_CARRY_RULES: &[StartOverCarryRule] = &[
    StartOverCarryRule {
        table: "operation",
        keep_rows_where: None,
        cleared_columns: &["target_node_id"],
        unlinked_columns: &[],
    },
    StartOverCarryRule {
        table: "operation_item",
        keep_rows_where: None,
        cleared_columns: &["node_id"],
        unlinked_columns: &[],
    },
    // Every backup: move backups, and the backups that hold previous versions.
    keep_every_row("backup"),
    keep_every_row("quarantine_entry"),
    keep_every_row("object_archive"),
    keep_every_row("object_archive_event"),
    keep_every_row("elevation_capability"),
    keep_every_row("archive_cleanup"),
    keep_every_row("permanent_delete_batch"),
    keep_every_row("permanent_delete_batch_item"),
    keep_every_row("final_disposition_guardian"),
    keep_every_row("permanent_delete_preview"),
    keep_every_row("permanent_delete_preview_item"),
    keep_every_row("mutation_space_effect"),
    // Safety names hold paths, not catalog ids, and must survive so the
    // Recycle Bin reconciler can still put files back or remove the names.
    keep_every_row("recycle_safety_link"),
    // A deleted backup stays deleted (and hidden) after Start over.
    keep_every_row("backup_deletion"),
    StartOverCarryRule {
        table: "edit_snapshot",
        keep_rows_where: None,
        cleared_columns: &[],
        unlinked_columns: &["node_id", "project_id"],
    },
    // The record of clean-ups of previous versions: the project id is a
    // catalog id, so it is cleared; the rest stays as the audit trail.
    StartOverCarryRule {
        table: "edit_snapshot_cleanup",
        keep_rows_where: None,
        cleared_columns: &["project_id"],
        unlinked_columns: &[],
    },
];

fn ensure_column(
    conn: &Connection,
    table: &str,
    column: &str,
    ty: &str,
) -> Result<(), rusqlite::Error> {
    let exists = || -> Result<bool, rusqlite::Error> {
        let mut statement = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(names.iter().any(|name| name == column))
    };
    if exists()? {
        return Ok(());
    }
    match conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {ty}")) {
        // Somebody else added it between the look and the change.
        Err(_) if exists()? => Ok(()),
        added => added,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two readers of a new list prepare the recovery tables at the same moment: both must
    /// find them ready.
    #[test]
    fn two_at_once_prepare_the_tables_of_a_new_list() {
        let dir = tempfile::tempdir().unwrap();
        for round in 0..12 {
            let path = dir.path().join(format!("{round}.sqlite3"));
            Connection::open(&path)
                .unwrap()
                .execute_batch("PRAGMA journal_mode=WAL;")
                .unwrap();
            let start = std::sync::Barrier::new(4);
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        let conn = Connection::open(&path).unwrap();
                        conn.busy_timeout(std::time::Duration::from_secs(5))
                            .unwrap();
                        start.wait();
                        ensure_journal_schema(&conn).unwrap();
                    });
                }
            });
        }
    }

    fn table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .is_ok()
    }

    fn index_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .is_ok()
    }

    #[test]
    fn every_journal_table_has_exactly_one_start_over_rule() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_journal_schema(&conn).unwrap();
        let mut statement = conn
            .prepare(
                "SELECT name FROM sqlite_master
                 WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
                 ORDER BY name",
            )
            .unwrap();
        let created: Vec<String> = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut ruled: Vec<String> = START_OVER_CARRY_RULES
            .iter()
            .map(|rule| rule.table.to_string())
            .collect();
        ruled.sort();
        let before_dedup = ruled.len();
        ruled.dedup();
        assert_eq!(
            before_dedup,
            ruled.len(),
            "a table has two start-over rules"
        );
        assert_eq!(
            created, ruled,
            "every journal table needs one start-over rule, and every rule a real table"
        );

        // Each rule's filter and cleared columns must be valid against the schema.
        for rule in START_OVER_CARRY_RULES {
            let filter = rule.keep_rows_where.unwrap_or("1");
            conn.query_row(
                &format!("SELECT COUNT(*) FROM main.{} WHERE ({filter})", rule.table),
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap_or_else(|error| panic!("{}: filter is invalid: {error}", rule.table));
            let mut columns = conn
                .prepare(&format!("PRAGMA table_info({})", rule.table))
                .unwrap();
            let columns: Vec<String> = columns
                .query_map([], |row| row.get(1))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            for column in rule.cleared_columns.iter().chain(rule.unlinked_columns) {
                assert!(
                    columns.iter().any(|found| found == column),
                    "{}.{column} does not exist",
                    rule.table
                );
            }
            for column in rule.cleared_columns {
                assert!(
                    !rule.unlinked_columns.contains(column),
                    "{}.{column} is both cleared and unlinked",
                    rule.table
                );
            }
        }
    }

    /// Keep Recovery keeps previous versions of edited files usable: their rows
    /// and the backups that hold their copies are all kept, and only the catalog
    /// ids are unlinked so a new scan can't point them at another file.
    #[test]
    fn start_over_keeps_every_backup_and_unlinks_previous_versions() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_journal_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO backup(id, level, destination, manifest_path, created_at)
               VALUES (1, 'standard', 'D:\\b1', 'D:\\b1\\m.json', 't'),
                      (2, 'minimal', 'D:\\snap', 'D:\\snap\\m.json', 't'),
                      (3, 'standard', 'D:\\b3', 'D:\\b3\\m.json', 't');
             INSERT INTO edit_snapshot(node_id, project_id, path, backup_id, bytes,
                                       blake3_before, origin, status, created_at)
               VALUES (7, 1, 'C:\\p\\a.md', 2, 1, 'h', 'manual', 'saved', 't');
             INSERT INTO operation(id, kind, status, plan_json, backup_id, created_at)
               VALUES (1, 'quarantine', 'completed', '{}', 3, 't');",
        )
        .unwrap();
        let rule_for = |table: &str| {
            START_OVER_CARRY_RULES
                .iter()
                .find(|rule| rule.table == table)
                .unwrap()
        };
        let backup = rule_for("backup");
        let filter = backup.keep_rows_where.unwrap_or("1");
        let mut statement = conn
            .prepare(&format!(
                "SELECT id FROM main.backup WHERE ({filter}) ORDER BY id"
            ))
            .unwrap();
        let kept: Vec<i64> = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(kept, vec![1, 2, 3], "the previous version's backup is kept");

        let snapshots = rule_for("edit_snapshot");
        assert_eq!(
            snapshots.keep_rows_where, None,
            "every previous version is kept"
        );
        assert!(snapshots.cleared_columns.is_empty());
        assert_eq!(snapshots.unlinked_columns, &["node_id", "project_id"]);
        assert_eq!(START_OVER_UNLINKED_ID, 0);
    }

    #[test]
    fn creates_journal_tables_idempotently() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_journal_schema(&conn).unwrap();
        // Idempotent: running twice must not error.
        ensure_journal_schema(&conn).unwrap();

        for table in [
            "operation",
            "operation_item",
            "backup",
            "quarantine_entry",
            "edit_snapshot",
        ] {
            assert!(table_exists(&conn, table), "missing table {table}");
        }

        let mut columns = conn.prepare("PRAGMA table_info(operation_item)").unwrap();
        let columns: Vec<String> = columns
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for column in [
            "expected_volume_id",
            "expected_file_id",
            "expected_blake3",
            "expected_modified_unix_seconds",
            "result_volume_id",
            "result_file_id",
            "result_blake3",
            "result_modified_unix_seconds",
            "detail",
        ] {
            assert!(
                columns.iter().any(|found| found == column),
                "missing {column}"
            );
        }
        for table in [
            "object_archive",
            "object_archive_event",
            "elevation_capability",
            "archive_cleanup",
            "permanent_delete_batch",
            "permanent_delete_batch_item",
            "final_disposition_guardian",
            "permanent_delete_preview",
            "permanent_delete_preview_item",
            "mutation_space_effect",
        ] {
            assert!(table_exists(&conn, table), "missing table {table}");
        }

        let mut batch_columns = conn
            .prepare("PRAGMA table_info(permanent_delete_batch)")
            .unwrap();
        let batch_columns: Vec<String> = batch_columns
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(batch_columns.iter().any(|column| column == "public_id"));
        let columns_for = |table: &str| -> Vec<String> {
            let mut statement = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            statement
                .query_map([], |row| row.get(1))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let elevation_columns = columns_for("elevation_capability");
        assert!(elevation_columns
            .iter()
            .any(|column| column == "transport_nonce"));
        let item_columns = columns_for("permanent_delete_batch_item");
        for column in [
            "elevation_capability_id",
            "capability_index",
            "archive_partial_path",
            "archive_initial_volume_id",
            "archive_initial_file_id",
            "archive_initial_bytes",
            "archive_initial_modified_unix_seconds",
            "archive_final_path",
            "archive_proof_volume_id",
            "archive_proof_file_id",
            "archive_proof_bytes",
            "archive_proof_modified_unix_seconds",
            "archive_proof_blake3",
            "archive_raw_backup_blake3",
            "archive_semantic_blake3",
            "archive_roundtrip_blake3",
            "archive_stream_count",
            "archive_security_stream_present",
            "archive_cleanup_complete",
            "archive_proof_schema",
        ] {
            assert!(
                item_columns.iter().any(|found| found == column),
                "missing {column}"
            );
        }
        let guardian_columns = columns_for("final_disposition_guardian");
        for column in [
            "batch_item_id",
            "operation_id",
            "nonce_digest",
            "guardian_pid",
            "guardian_started_100ns",
            "guardian_image_sha256",
            "expected_volume_id",
            "expected_file_id",
            "expected_bytes",
            "expected_modified_unix_seconds",
            "receipt_path",
            "receipt_volume_id",
            "receipt_file_id",
            "receipt_key_dpapi",
            "receipt_cleanup_complete",
            "state",
            "disposition_mode",
            "error",
        ] {
            assert!(
                guardian_columns.iter().any(|found| found == column),
                "missing guardian column {column}"
            );
        }
        let guardian_schema: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master
                 WHERE type = 'table' AND name = 'final_disposition_guardian'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(guardian_schema.contains("cancellation_pending_retained"));
        assert!(guardian_schema.contains("extendedOnClose"));
        for index in [
            "idx_object_archive_entry",
            "idx_object_archive_path_nocase",
            "idx_object_archive_legacy_source_nocase",
            "idx_elevation_capability_nonce",
            "idx_elevation_capability_request",
            "idx_elevation_capability_transport_nonce",
            "idx_permanent_delete_batch_public_id",
            "idx_final_disposition_guardian_recovery",
        ] {
            assert!(index_exists(&conn, index), "missing index {index}");
        }
    }

    #[test]
    fn review_delete_journal_schema_is_idempotent_and_upgrades_old_databases() {
        // An older database: operation_item without the review-delete columns
        // and no safety-name table.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE operation (
               id INTEGER PRIMARY KEY, kind TEXT NOT NULL, status TEXT NOT NULL,
               plan_json TEXT NOT NULL, created_at TEXT NOT NULL
             );
             CREATE TABLE operation_item (
               id INTEGER PRIMARY KEY,
               operation_id INTEGER NOT NULL REFERENCES operation(id) ON DELETE CASCADE,
               node_id INTEGER, action TEXT NOT NULL, from_path TEXT, to_path TEXT,
               bytes INTEGER, checksum_before TEXT, checksum_after TEXT,
               status TEXT NOT NULL
             );
             INSERT INTO operation(id, kind, status, plan_json, created_at)
               VALUES (1, 'quarantine', 'done', '{}', 't');
             INSERT INTO operation_item(operation_id, action, from_path, status)
               VALUES (1, 'move_bound', 'C:\\p\\a', 'done');",
        )
        .unwrap();
        ensure_journal_schema(&conn).unwrap();
        ensure_journal_schema(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(operation_item)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for column in ["reason_code", "item_seq", "detail", "expected_file_id"] {
            assert!(
                columns.iter().any(|found| found == column),
                "missing {column}"
            );
        }
        let kept: (String, Option<String>) = conn
            .query_row(
                "SELECT status, reason_code FROM operation_item WHERE operation_id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(kept, ("done".to_string(), None), "old rows are untouched");

        assert!(table_exists(&conn, "recycle_safety_link"));
        assert!(index_exists(&conn, "idx_recycle_safety_link_op"));
        let insert = |status: &str, net: &str| {
            conn.execute(
                "INSERT INTO recycle_safety_link(
                    operation_id, item_seq, original_path, net_path, volume_serial,
                    file_id, status, created_at, updated_at
                 ) VALUES (1, 0, 'C:\\p\\a', ?2, 'vol', '0x1', ?1, 't', 't')",
                [status, net],
            )
        };
        for (index, status) in ["created", "removed", "restored"].into_iter().enumerate() {
            insert(status, &format!("C:\\net\\{index}")).unwrap();
        }
        assert!(
            insert("deleted", "C:\\net\\x").is_err(),
            "status is checked"
        );
        assert!(
            insert("created", "C:\\net\\0").is_err(),
            "a safety name is journaled once per operation"
        );
        let rule = START_OVER_CARRY_RULES
            .iter()
            .find(|rule| rule.table == "recycle_safety_link")
            .expect("the safety names cross a start over");
        assert_eq!(rule.keep_rows_where, None);
        assert!(rule.cleared_columns.is_empty() && rule.unlinked_columns.is_empty());
    }

    #[test]
    fn space_effects_are_recorded_once_and_recycle_frees_nothing() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_journal_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO operation(id, kind, status, plan_json, created_at)
               VALUES (1, 'delete_no_backup', 'executing', '{}', 't'),
                      (2, 'recycle', 'executing', '{}', 't');
             INSERT INTO operation_item(id, operation_id, action, status)
               VALUES (10, 1, 'review_delete_file', 'deleting'),
                      (20, 2, 'recycle_file', 'recycling');",
        )
        .unwrap();
        assert!(record_space_effect(
            &conn,
            1,
            10,
            "vol",
            SpaceEffectStage::SourceDeletedNoBackup,
            500
        )
        .unwrap());
        assert!(
            !record_space_effect(
                &conn,
                1,
                10,
                "vol",
                SpaceEffectStage::SourceDeletedNoBackup,
                500
            )
            .unwrap(),
            "a second record for the same item and stage is ignored"
        );
        assert!(
            record_space_effect(&conn, 2, 20, "vol", SpaceEffectStage::SentToRecycleBin, 700)
                .unwrap()
        );
        let rows: Vec<(i64, String, i64)> = conn
            .prepare(
                "SELECT operation_item_id, lifecycle_stage, logical_bytes
                 FROM mutation_space_effect ORDER BY operation_item_id",
            )
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (10, "source_deleted_no_backup".to_string(), 500),
                (20, "sent_to_recycle_bin".to_string(), 0),
            ]
        );
        let names: Vec<&str> = SpaceEffectStage::ALL
            .iter()
            .map(|stage| stage.as_str())
            .collect();
        assert_eq!(
            names,
            [
                "holding_object_removed",
                "source_deleted_after_backup",
                "source_deleted_no_backup",
                "sent_to_recycle_bin"
            ]
        );
        for stage in SpaceEffectStage::ALL {
            assert_eq!(SpaceEffectStage::parse(stage.as_str()), Some(stage));
        }
    }

    #[test]
    fn upgrades_legacy_elevation_capability_with_recovery_nonce() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE elevation_capability (
               id INTEGER PRIMARY KEY,
               operation_id INTEGER NOT NULL,
               request_digest TEXT NOT NULL,
               nonce_digest TEXT NOT NULL,
               helper_image_sha256 TEXT,
               status TEXT NOT NULL,
               issued_at TEXT NOT NULL,
               finished_at TEXT,
               error TEXT
             );",
        )
        .unwrap();

        ensure_journal_schema(&conn).unwrap();
        ensure_journal_schema(&conn).unwrap();

        let columns: Vec<String> = conn
            .prepare("PRAGMA table_info(elevation_capability)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(columns.iter().any(|column| column == "transport_nonce"));
        assert!(columns.iter().any(|column| column == "consumed_at"));
        assert!(index_exists(
            &conn,
            "idx_elevation_capability_transport_nonce"
        ));

        conn.execute(
            "INSERT INTO elevation_capability(
                operation_id, request_digest, transport_nonce, nonce_digest,
                status, issued_at
             ) VALUES(1, 'request-a', ?1, 'digest-a', 'issued', 'now')",
            ["ab".repeat(32)],
        )
        .unwrap();
        let duplicate = conn.execute(
            "INSERT INTO elevation_capability(
                operation_id, request_digest, transport_nonce, nonce_digest,
                status, issued_at
             ) VALUES(2, 'request-b', ?1, 'digest-b', 'issued', 'now')",
            ["ab".repeat(32)],
        );
        assert!(duplicate.is_err(), "transport nonces must remain unique");
    }
}
