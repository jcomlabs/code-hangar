//! Every SQL statement of the delete, Recovery and final-remove commands must
//! at least prepare against the real database: the app schema plus the
//! mutation journal. A statement only a native or failure path runs is still
//! parsed and resolved here, so a syntax or column error fails CI instead of a
//! real delete. The scanner is shared with hangar-mutation.

#[path = "../../hangar-mutation/src/sql_literals.rs"]
mod sql_literals;

use crate::{AppState, DbError};
use sql_literals::{formatted_sql_lines, production_sql, unpreparable};

const SOURCES: &[(&str, &str)] = &[
    ("lib.rs", include_str!("lib.rs")),
    ("delete_flow.rs", include_str!("delete_flow.rs")),
    ("edit_snapshot.rs", include_str!("edit_snapshot.rs")),
    ("start_over.rs", include_str!("start_over.rs")),
];

fn with_full_schema<T>(check: impl Fn(&rusqlite::Connection) -> T) -> T {
    let state = AppState::memory().unwrap();
    state
        .db()
        .unwrap()
        .with_recovery_writer(|conn| {
            hangar_mutation::ensure_journal_schema(conn)
                .map_err(|error| DbError::FileRead(error.to_string()))?;
            Ok(check(conn))
        })
        .unwrap()
}

#[test]
fn every_delete_and_recovery_sql_statement_prepares() {
    let failures: Vec<String> = with_full_schema(|conn| {
        SOURCES
            .iter()
            .flat_map(|(file, source)| unpreparable(conn, file, source))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "{} SQL statement(s) do not prepare:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Guards against a vacuous pass: the scan must keep finding the journal
/// statements of both files.
#[test]
fn the_scan_sees_the_delete_and_recovery_statements() {
    // delete_flow.rs hands almost everything to hangar-mutation; the few
    // statements it owns must stay visible.
    for (file, at_least) in [("lib.rs", 12), ("delete_flow.rs", 4)] {
        let (_, source) = SOURCES.iter().find(|(name, _)| *name == file).unwrap();
        let seen = production_sql(source).len();
        assert!(
            seen >= at_least,
            "{file}: the SQL scan found only {seen} statement(s), expected at least {at_least}"
        );
    }
}

/// `format!` SQL is only SQL once rendered, so each template is pinned here
/// and rendered by its own test below.
#[test]
fn dynamic_sql_templates_are_known() {
    let dynamic: Vec<(&str, usize)> = SOURCES
        .iter()
        .flat_map(|(file, source)| {
            formatted_sql_lines(source)
                .into_iter()
                .map(move |line| (*file, line))
        })
        .collect();
    let files: Vec<&str> = dynamic.iter().map(|(file, _)| *file).collect();
    // recovery_pending, pending_final_remove_batches and load_activity_items.
    assert_eq!(files, vec!["lib.rs", "lib.rs", "lib.rs"], "{dynamic:?}");
}

/// Renders and runs each `format!` statement through the function that owns it.
#[test]
fn dynamic_delete_and_recovery_sql_runs() {
    let state = AppState::memory().unwrap();
    let pending = crate::recovery_pending(&state).unwrap();
    assert!(!pending.pending);
    with_full_schema(|conn| {
        assert!(crate::pending_final_remove_batches(conn)
            .unwrap()
            .is_empty());
        assert!(crate::load_activity_items(conn, &[1, 2])
            .unwrap()
            .is_empty());
    });
}
