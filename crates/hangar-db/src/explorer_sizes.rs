//! Explorer: the folder sizes a drive measurement keeps (owner decisions, 20 Nov 2026).
//!
//! Only folder totals are stored, never a file. A measurement keeps the folders
//! that are big (or hold many files), the first level of each drive, and every
//! folder on the way to a project; the rest are small and are measured live when
//! a folder is opened. Each row carries the measurement's generation, so a new
//! measurement replaces the old one without a moment where the drive looks empty.

use rusqlite::{params, Connection, OptionalExtension};

use super::{now, Db, DbResult};

pub(crate) fn ensure_explorer_schema(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS explorer_drive (
           drive TEXT PRIMARY KEY,
           generation INTEGER NOT NULL,
           measured_at TEXT NOT NULL,
           total_bytes INTEGER NOT NULL,
           file_count INTEGER NOT NULL,
           folder_count INTEGER NOT NULL,
           skipped_count INTEGER NOT NULL,
           complete INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS explorer_folder (
           path_key TEXT PRIMARY KEY,
           drive TEXT NOT NULL,
           parent_key TEXT NOT NULL,
           total_bytes INTEGER NOT NULL,
           file_count INTEGER NOT NULL,
           folder_count INTEGER NOT NULL,
           newest_ms INTEGER,
           skipped_count INTEGER NOT NULL,
           generation INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_explorer_folder_parent
           ON explorer_folder(parent_key);
         CREATE INDEX IF NOT EXISTS idx_explorer_folder_drive
           ON explorer_folder(drive, generation);",
    )?;
    Ok(())
}

/// One stored folder total. `path_key` is the folder's lower-case path with
/// backslashes and no trailing separator (`c:` for a drive's root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerFolderSize {
    pub path_key: String,
    pub parent_key: String,
    pub total_bytes: u64,
    pub file_count: u64,
    pub folder_count: u64,
    pub newest_ms: Option<i64>,
    pub skipped_count: u64,
}

/// What the last measurement of a drive found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorerDriveSummary {
    pub drive: String,
    pub generation: i64,
    pub measured_at: String,
    pub total_bytes: u64,
    pub file_count: u64,
    pub folder_count: u64,
    pub skipped_count: u64,
    /// False when the measurement was stopped before the end.
    pub complete: bool,
}

fn as_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn as_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn size_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExplorerFolderSize> {
    Ok(ExplorerFolderSize {
        path_key: row.get(0)?,
        parent_key: row.get(1)?,
        total_bytes: as_u64(row.get(2)?),
        file_count: as_u64(row.get(3)?),
        folder_count: as_u64(row.get(4)?),
        newest_ms: row.get(5)?,
        skipped_count: as_u64(row.get(6)?),
    })
}

const SIZE_COLUMNS: &str =
    "path_key, parent_key, total_bytes, file_count, folder_count, newest_ms, skipped_count";

impl Db {
    /// The generation a new measurement of `drive` writes with.
    pub fn explorer_next_generation(&self, drive: &str) -> DbResult<i64> {
        self.with_read_conn(|conn| {
            if !explorer_tables_exist(conn)? {
                return Ok(1);
            }
            let last: Option<i64> = conn
                .query_row(
                    "SELECT MAX(generation) FROM explorer_folder WHERE drive = ?1",
                    params![drive],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();
            Ok(last.unwrap_or(0) + 1)
        })
    }

    /// Store one small batch of measured folders (one short transaction, so a
    /// measurement never holds the database for long).
    pub fn explorer_store_sizes(
        &self,
        drive: &str,
        generation: i64,
        sizes: &[ExplorerFolderSize],
    ) -> DbResult<()> {
        if sizes.is_empty() {
            return Ok(());
        }
        self.with_writer(|conn| {
            ensure_explorer_schema(conn)?;
            let tx = conn.transaction()?;
            {
                let mut insert = tx.prepare_cached(
                    "INSERT OR REPLACE INTO explorer_folder(
                       path_key, drive, parent_key, total_bytes, file_count, folder_count,
                       newest_ms, skipped_count, generation
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?;
                for size in sizes {
                    insert.execute(params![
                        size.path_key,
                        drive,
                        size.parent_key,
                        as_i64(size.total_bytes),
                        as_i64(size.file_count),
                        as_i64(size.folder_count),
                        size.newest_ms,
                        as_i64(size.skipped_count),
                        generation
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// A measurement ended. A complete one drops what older measurements of the
    /// drive left; a stopped one keeps them (its own rows are right, the older
    /// ones are the best known for the rest).
    pub fn explorer_finish_drive(&self, summary: &ExplorerDriveSummary) -> DbResult<()> {
        self.with_writer(|conn| {
            ensure_explorer_schema(conn)?;
            let tx = conn.transaction()?;
            let previous_complete: bool = tx
                .query_row(
                    "SELECT complete FROM explorer_drive WHERE drive = ?1",
                    params![summary.drive],
                    |row| row.get::<_, i64>(0),
                )
                .optional()?
                .is_some_and(|complete| complete != 0);
            if summary.complete {
                tx.execute(
                    "DELETE FROM explorer_folder WHERE drive = ?1 AND generation <> ?2",
                    params![summary.drive, summary.generation],
                )?;
            }
            // A stopped measurement doesn't replace a complete one's summary.
            if summary.complete || !previous_complete {
                tx.execute(
                    "INSERT OR REPLACE INTO explorer_drive(
                       drive, generation, measured_at, total_bytes, file_count, folder_count,
                       skipped_count, complete
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        summary.drive,
                        summary.generation,
                        if summary.measured_at.is_empty() {
                            now()
                        } else {
                            summary.measured_at.clone()
                        },
                        as_i64(summary.total_bytes),
                        as_i64(summary.file_count),
                        as_i64(summary.folder_count),
                        as_i64(summary.skipped_count),
                        i64::from(summary.complete)
                    ],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Re-measured one folder: replace what was stored inside it and move every
    /// stored folder above it by the difference, so their totals stay right.
    pub fn explorer_replace_subtree(
        &self,
        drive: &str,
        root_key: &str,
        ancestor_keys: &[String],
        sizes: &[ExplorerFolderSize],
    ) -> DbResult<()> {
        let Some(new_root) = sizes.iter().find(|size| size.path_key == root_key).cloned() else {
            return Ok(());
        };
        self.with_writer(|conn| {
            ensure_explorer_schema(conn)?;
            let tx = conn.transaction()?;
            let generation: i64 = tx
                .query_row(
                    "SELECT generation FROM explorer_drive WHERE drive = ?1",
                    params![drive],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(1);
            let old_root: Option<(i64, i64, i64)> = tx
                .query_row(
                    "SELECT total_bytes, file_count, folder_count FROM explorer_folder
                     WHERE path_key = ?1",
                    params![root_key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let prefix = format!("{}\\", root_key.trim_end_matches('\\'));
            tx.execute(
                "DELETE FROM explorer_folder
                 WHERE path_key = ?1 OR substr(path_key, 1, length(?2)) = ?2",
                params![root_key, prefix],
            )?;
            {
                let mut insert = tx.prepare_cached(
                    "INSERT OR REPLACE INTO explorer_folder(
                       path_key, drive, parent_key, total_bytes, file_count, folder_count,
                       newest_ms, skipped_count, generation
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                )?;
                for size in sizes {
                    insert.execute(params![
                        size.path_key,
                        drive,
                        size.parent_key,
                        as_i64(size.total_bytes),
                        as_i64(size.file_count),
                        as_i64(size.folder_count),
                        size.newest_ms,
                        as_i64(size.skipped_count),
                        generation
                    ])?;
                }
            }
            // Only a folder that was stored before has a known old total; the
            // ancestors of one that wasn't already included it, unchanged or not.
            if let Some((old_bytes, old_files, old_folders)) = old_root {
                let delta_bytes = as_i64(new_root.total_bytes) - old_bytes;
                let delta_files = as_i64(new_root.file_count) - old_files;
                let delta_folders = as_i64(new_root.folder_count) - old_folders;
                for key in ancestor_keys {
                    tx.execute(
                        "UPDATE explorer_folder
                         SET total_bytes = MAX(0, total_bytes + ?2),
                             file_count = MAX(0, file_count + ?3),
                             folder_count = MAX(0, folder_count + ?4)
                         WHERE path_key = ?1",
                        params![key, delta_bytes, delta_files, delta_folders],
                    )?;
                }
                if ancestor_keys.iter().any(|key| key == drive) {
                    tx.execute(
                        "UPDATE explorer_drive
                         SET total_bytes = MAX(0, total_bytes + ?2),
                             file_count = MAX(0, file_count + ?3),
                             folder_count = MAX(0, folder_count + ?4)
                         WHERE drive = ?1",
                        params![drive, delta_bytes, delta_files, delta_folders],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// The stored total of one folder.
    pub fn explorer_folder_size(&self, path_key: &str) -> DbResult<Option<ExplorerFolderSize>> {
        self.with_read_conn(|conn| {
            if !explorer_tables_exist(conn)? {
                return Ok(None);
            }
            Ok(conn
                .query_row(
                    &format!("SELECT {SIZE_COLUMNS} FROM explorer_folder WHERE path_key = ?1"),
                    params![path_key],
                    size_from_row,
                )
                .optional()?)
        })
    }

    /// The stored totals of a folder's direct subfolders.
    pub fn explorer_child_sizes(&self, parent_key: &str) -> DbResult<Vec<ExplorerFolderSize>> {
        self.with_read_conn(|conn| {
            if !explorer_tables_exist(conn)? {
                return Ok(Vec::new());
            }
            let mut statement = conn.prepare_cached(&format!(
                "SELECT {SIZE_COLUMNS} FROM explorer_folder WHERE parent_key = ?1"
            ))?;
            let rows = statement.query_map(params![parent_key], size_from_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// What the last measurement of each drive found.
    pub fn explorer_drive_summaries(&self) -> DbResult<Vec<ExplorerDriveSummary>> {
        self.with_read_conn(|conn| {
            if !explorer_tables_exist(conn)? {
                return Ok(Vec::new());
            }
            let mut statement = conn.prepare_cached(
                "SELECT drive, generation, measured_at, total_bytes, file_count, folder_count,
                        skipped_count, complete
                 FROM explorer_drive ORDER BY drive",
            )?;
            let rows = statement.query_map([], |row| {
                Ok(ExplorerDriveSummary {
                    drive: row.get(0)?,
                    generation: row.get(1)?,
                    measured_at: row.get(2)?,
                    total_bytes: as_u64(row.get(3)?),
                    file_count: as_u64(row.get(4)?),
                    folder_count: as_u64(row.get(5)?),
                    skipped_count: as_u64(row.get(6)?),
                    complete: row.get::<_, i64>(7)? != 0,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }
}

fn explorer_tables_exist(conn: &Connection) -> DbResult<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master
         WHERE type = 'table' AND name IN ('explorer_folder', 'explorer_drive')",
        [],
        |row| row.get(0),
    )?;
    Ok(count == 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(key: &str, parent: &str, bytes: u64) -> ExplorerFolderSize {
        ExplorerFolderSize {
            path_key: key.into(),
            parent_key: parent.into(),
            total_bytes: bytes,
            file_count: 1,
            folder_count: 0,
            newest_ms: None,
            skipped_count: 0,
        }
    }

    fn summary(generation: i64, complete: bool, bytes: u64) -> ExplorerDriveSummary {
        ExplorerDriveSummary {
            drive: "c:".into(),
            generation,
            measured_at: String::new(),
            total_bytes: bytes,
            file_count: 1,
            folder_count: 1,
            skipped_count: 0,
            complete,
        }
    }

    #[test]
    fn a_new_measurement_replaces_the_old_one_only_when_it_finishes() {
        let db = Db::open_memory().unwrap();
        assert!(db.explorer_child_sizes("c:").unwrap().is_empty());
        let first = db.explorer_next_generation("c:").unwrap();
        db.explorer_store_sizes(
            "c:",
            first,
            &[size("c:\\old", "c:", 10), size("c:", "", 10)],
        )
        .unwrap();
        db.explorer_finish_drive(&summary(first, true, 10)).unwrap();

        let second = db.explorer_next_generation("c:").unwrap();
        assert_eq!(second, first + 1);
        db.explorer_store_sizes("c:", second, &[size("c:\\new", "c:", 20)])
            .unwrap();
        // Stopped: the old rows stay, and so does the complete summary.
        db.explorer_finish_drive(&summary(second, false, 20))
            .unwrap();
        let children = db.explorer_child_sizes("c:").unwrap();
        assert_eq!(children.len(), 2);
        assert!(db.explorer_drive_summaries().unwrap()[0].complete);

        let third = db.explorer_next_generation("c:").unwrap();
        db.explorer_store_sizes(
            "c:",
            third,
            &[size("c:\\new", "c:", 30), size("c:", "", 30)],
        )
        .unwrap();
        db.explorer_finish_drive(&summary(third, true, 30)).unwrap();
        let children = db.explorer_child_sizes("c:").unwrap();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].total_bytes, 30);
        assert_eq!(db.explorer_drive_summaries().unwrap()[0].total_bytes, 30);
    }

    #[test]
    fn re_measuring_one_folder_keeps_the_folders_above_it_right() {
        let db = Db::open_memory().unwrap();
        let generation = db.explorer_next_generation("c:").unwrap();
        db.explorer_store_sizes(
            "c:",
            generation,
            &[
                size("c:", "", 1000),
                size("c:\\users", "c:", 800),
                size("c:\\users\\me", "c:\\users", 600),
                size("c:\\users\\me\\big", "c:\\users\\me", 500),
                size("c:\\users\\meadow", "c:\\users", 100),
            ],
        )
        .unwrap();
        db.explorer_finish_drive(&summary(generation, true, 1000))
            .unwrap();

        // c:\users\me shrank from 600 to 100; its old subfolder is gone.
        db.explorer_replace_subtree(
            "c:",
            "c:\\users\\me",
            &["c:\\users".into(), "c:".into()],
            &[size("c:\\users\\me", "c:\\users", 100)],
        )
        .unwrap();
        assert_eq!(
            db.explorer_folder_size("c:\\users")
                .unwrap()
                .unwrap()
                .total_bytes,
            300
        );
        assert_eq!(
            db.explorer_folder_size("c:").unwrap().unwrap().total_bytes,
            500
        );
        assert_eq!(db.explorer_drive_summaries().unwrap()[0].total_bytes, 500);
        assert!(db
            .explorer_folder_size("c:\\users\\me\\big")
            .unwrap()
            .is_none());
        // A sibling whose name starts the same way is untouched.
        assert_eq!(
            db.explorer_folder_size("c:\\users\\meadow")
                .unwrap()
                .unwrap()
                .total_bytes,
            100
        );
    }
}
