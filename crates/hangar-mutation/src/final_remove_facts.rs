//! Read-only facts about one group of a stored preview for Recovery's Delete permanently, for the
//! AI Connector's Second opinion.
//!
//! Every statement here is a `SELECT`. Nothing is built, claimed, consumed or written: the
//! preview must already exist (Recovery built it when the person pressed Delete permanently),
//! and a preview that is missing, used, expired or has another digest is refused. The caller
//! turns these counts into evidence; no path, held location or file body leaves this module
//! except the originating operation's own `plan_json`, which the caller reads only for its
//! target (project, node, kind and display name).

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;

/// The most distinct blocked reasons reported. Reason codes are fixed identifiers.
const MAX_REASONS: usize = 8;

/// The operation that moved a group's files out of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalRemoveGroupOperation {
    pub id: i64,
    pub kind: String,
    pub created_at: String,
    pub plan_json: String,
}

/// Counts for one group of one stored preview. Built only from existing rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalRemoveGroupFacts {
    pub expires_at: String,
    /// Objects of this group in the preview.
    pub objects: u64,
    /// Objects that can be deleted as they are.
    pub ready: u64,
    /// Objects that first need a complete archive (Windows asks for permission).
    pub needs_archive: u64,
    /// Objects that stay (with their reason codes below).
    pub blocked: u64,
    /// Blocked reason codes and how many objects have each, most frequent first.
    pub blocked_reasons: Vec<(String, u64)>,
    /// Logical bytes of the held copies.
    pub bytes: u64,
    /// Objects whose move had a backup that was checked.
    pub with_verified_backup: u64,
    /// The operations that moved these objects (normally one: a group is one move).
    pub operations: Vec<FinalRemoveGroupOperation>,
}

/// Why no facts were read. The caller shows its own plain sentence for each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinalRemoveFactsError {
    /// No preview with this id and digest.
    NotFound,
    /// The preview was already used by a delete.
    Used,
    /// The preview is more than its lifetime old.
    Expired,
    /// The group isn't in this preview.
    GroupNotInPreview,
    /// The database couldn't be read.
    Database(String),
}

impl From<rusqlite::Error> for FinalRemoveFactsError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

/// Reads the facts for `group_id` in the stored preview `preview_id`, whose digest must equal
/// `digest`. Refuses a missing, used or expired preview before reading anything else.
pub fn final_remove_group_facts(
    conn: &Connection,
    preview_id: &str,
    digest: &str,
    group_id: &str,
    now: DateTime<Utc>,
) -> Result<FinalRemoveGroupFacts, FinalRemoveFactsError> {
    let header = conn
        .query_row(
            "SELECT preview_digest, expires_at, consumed_at
             FROM permanent_delete_preview WHERE preview_id = ?1",
            params![preview_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?;
    let (stored_digest, expires_at, consumed_at) = header.ok_or(FinalRemoveFactsError::NotFound)?;
    if stored_digest != digest {
        return Err(FinalRemoveFactsError::NotFound);
    }
    if consumed_at.is_some() {
        return Err(FinalRemoveFactsError::Used);
    }
    let expiry = DateTime::parse_from_rfc3339(&expires_at)
        .map_err(|_| FinalRemoveFactsError::Expired)?
        .with_timezone(&Utc);
    if expiry <= now {
        return Err(FinalRemoveFactsError::Expired);
    }

    let mut statement = conn.prepare(
        "SELECT p.eligibility, p.reason, COALESCE(qe.size, 0),
                COALESCE(b.verified, 0), qe.operation_id
         FROM permanent_delete_preview_item p
         JOIN quarantine_entry qe ON qe.id = p.quarantine_entry_id
         LEFT JOIN backup b ON b.id = qe.backup_id
         WHERE p.preview_id = ?1 AND p.removal_group_id = ?2
         ORDER BY p.ordinal",
    )?;
    let rows = statement
        .query_map(params![preview_id, group_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, i64>(2)?.max(0) as u64,
                row.get::<_, i64>(3)? == 1,
                row.get::<_, Option<i64>>(4)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    if rows.is_empty() {
        return Err(FinalRemoveFactsError::GroupNotInPreview);
    }

    let mut facts = FinalRemoveGroupFacts {
        expires_at,
        objects: rows.len() as u64,
        ready: 0,
        needs_archive: 0,
        blocked: 0,
        blocked_reasons: Vec::new(),
        bytes: 0,
        with_verified_backup: 0,
        operations: Vec::new(),
    };
    let mut reasons = BTreeMap::<String, u64>::new();
    let mut operation_ids = Vec::new();
    for (eligibility, reason, bytes, verified, operation_id) in rows {
        match eligibility.as_str() {
            "ready" => facts.ready += 1,
            "needsArchiveV2" => facts.needs_archive += 1,
            _ => {
                facts.blocked += 1;
                *reasons
                    .entry(reason.unwrap_or_else(|| "unknown".into()))
                    .or_default() += 1;
            }
        }
        facts.bytes = facts.bytes.saturating_add(bytes);
        facts.with_verified_backup += u64::from(verified);
        if let Some(id) = operation_id {
            if !operation_ids.contains(&id) {
                operation_ids.push(id);
            }
        }
    }
    let mut reasons = reasons.into_iter().collect::<Vec<_>>();
    reasons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    reasons.truncate(MAX_REASONS);
    facts.blocked_reasons = reasons;

    let mut operation =
        conn.prepare("SELECT id, kind, created_at, plan_json FROM operation WHERE id = ?1")?;
    for id in operation_ids {
        if let Some(row) = operation
            .query_row(params![id], |row| {
                Ok(FinalRemoveGroupOperation {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    created_at: row.get(2)?,
                    plan_json: row.get(3)?,
                })
            })
            .optional()?
        {
            facts.operations.push(row);
        }
    }
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_final_remove_preview, ensure_journal_schema, FinalRemoveScope};

    fn seed_move(conn: &Connection, id: i64, group: &str, plan_json: &str) {
        conn.execute(
            "INSERT INTO operation(id, kind, status, plan_json, target_fingerprint, created_at)
             VALUES(?1, 'quarantine', 'done', ?2, ?3, '2026-08-23T00:00:00Z')",
            params![id, plan_json, format!("v2:{}", "ab".repeat(32))],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO backup(id, level, destination, manifest_path, verified, created_at)
             VALUES(?1, 'full', 'C:\\backup', 'C:\\backup\\manifest.json', 1,
                    '2026-08-23T00:00:00Z')",
            [id],
        )
        .unwrap();
        let original = format!("C:\\project\\{id}.bin");
        let held = format!("C:\\holding\\{id}.bin");
        conn.execute(
            "INSERT INTO quarantine_entry(
                id, operation_id, original_path, quarantine_path, size, backup_id,
                status, manifest_json, removal_group_id
             ) VALUES(?1, ?1, ?2, ?3, 7, ?1, 'quarantined', '{}', ?4)",
            params![id, original, held, group],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO operation_item(
                operation_id, action, from_path, to_path, bytes, checksum_after,
                result_volume_id, result_file_id, result_blake3,
                result_modified_unix_seconds, status
             ) VALUES(?1, 'move', ?2, ?3, 7, ?4, 'volume-c', ?5, ?4, 42, 'done')",
            params![id, original, held, "12".repeat(32), format!("file-{id}")],
        )
        .unwrap();
    }

    fn database() -> (Connection, String, String) {
        let conn = Connection::open_in_memory().unwrap();
        ensure_journal_schema(&conn).unwrap();
        seed_move(&conn, 1, "operation:1", r#"{"target":{"projectId":7}}"#);
        seed_move(&conn, 2, "operation:2", r#"{"target":{"projectId":8}}"#);
        let preview = build_final_remove_preview(
            &conn,
            FinalRemoveScope::Groups {
                group_ids: vec!["operation:1".into(), "operation:2".into()],
            },
        )
        .unwrap();
        (conn, preview.preview_id, preview.preview_digest)
    }

    fn row_count(conn: &Connection) -> i64 {
        [
            "operation",
            "operation_item",
            "quarantine_entry",
            "permanent_delete_preview",
            "permanent_delete_preview_item",
            "permanent_delete_batch",
            "permanent_delete_batch_item",
        ]
        .iter()
        .map(|table| {
            conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        })
        .sum()
    }

    #[test]
    fn reads_one_group_of_a_stored_preview_and_writes_nothing() {
        let (conn, id, digest) = database();
        let rows = row_count(&conn);
        let changes = conn.total_changes();
        let consumed_before: Option<String> = conn
            .query_row(
                "SELECT consumed_at FROM permanent_delete_preview WHERE preview_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .unwrap();
        let facts =
            final_remove_group_facts(&conn, &id, &digest, "operation:1", Utc::now()).unwrap();
        assert_eq!(facts.objects, 1);
        assert_eq!(
            facts.objects,
            facts.ready + facts.needs_archive + facts.blocked
        );
        assert_eq!(facts.bytes, 7);
        assert_eq!(facts.with_verified_backup, 1);
        assert_eq!(facts.operations.len(), 1);
        assert_eq!(facts.operations[0].id, 1);
        assert_eq!(
            facts.operations[0].plan_json,
            r#"{"target":{"projectId":7}}"#
        );
        // Only SELECTs ran: no row, no change counter, no claim of the preview.
        assert_eq!(conn.total_changes(), changes);
        assert_eq!(row_count(&conn), rows);
        let consumed_after: Option<String> = conn
            .query_row(
                "SELECT consumed_at FROM permanent_delete_preview WHERE preview_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(consumed_before, consumed_after);
    }

    #[test]
    fn a_missing_used_expired_or_other_preview_is_refused() {
        let (conn, id, digest) = database();
        let read = |group: &str, digest: &str, now: DateTime<Utc>| {
            final_remove_group_facts(&conn, &id, digest, group, now)
        };
        assert_eq!(
            final_remove_group_facts(&conn, "no-such-preview", &digest, "operation:1", Utc::now()),
            Err(FinalRemoveFactsError::NotFound)
        );
        assert_eq!(
            read("operation:1", "another-digest", Utc::now()),
            Err(FinalRemoveFactsError::NotFound)
        );
        assert_eq!(
            read("operation:9", &digest, Utc::now()),
            Err(FinalRemoveFactsError::GroupNotInPreview)
        );
        let later = Utc::now() + chrono::Duration::minutes(30);
        assert_eq!(
            read("operation:1", &digest, later),
            Err(FinalRemoveFactsError::Expired)
        );
        conn.execute(
            "UPDATE permanent_delete_preview SET consumed_at = '2026-08-23T00:00:00Z'
             WHERE preview_id = ?1",
            [&id],
        )
        .unwrap();
        assert_eq!(
            read("operation:1", &digest, Utc::now()),
            Err(FinalRemoveFactsError::Used)
        );
    }

    #[test]
    fn the_module_only_selects() {
        let source = include_str!("final_remove_facts.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        let upper = production.to_ascii_uppercase();
        // Every SQL statement starts right after its opening quote.
        for verb in [
            "INSERT", "UPDATE", "DELETE", "REPLACE", "CREATE", "DROP", "ALTER",
        ] {
            assert!(
                !upper.contains(&format!("\"{verb}")),
                "{verb} in the read-only facts"
            );
        }
        for call in [
            ".execute(",
            "execute_batch",
            "transaction",
            "build_final_remove_preview",
            "crate::final_remove::",
        ] {
            assert!(!production.contains(call), "{call} in the read-only facts");
        }
    }
}
