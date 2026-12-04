//! Every SQL statement this crate ships must at least prepare against the
//! real journal schema, including the ones only a native, elevated or failure
//! path runs. See `sql_literals` for how the literals are found.

use crate::sql_literals::{formatted_sql_lines, production_sql, unpreparable};
use rusqlite::Connection;

/// Each production source file of the crate, by name.
const SOURCES: &[(&str, &str)] = &[
    ("backup.rs", include_str!("backup.rs")),
    ("backup_delete.rs", include_str!("backup_delete.rs")),
    ("bound_fs.rs", include_str!("bound_fs.rs")),
    ("confirm.rs", include_str!("confirm.rs")),
    ("elevated_helper.rs", include_str!("elevated_helper.rs")),
    ("elevated_protocol.rs", include_str!("elevated_protocol.rs")),
    (
        "elevated_transport.rs",
        include_str!("elevated_transport.rs"),
    ),
    ("final_remove.rs", include_str!("final_remove.rs")),
    (
        "final_remove_facts.rs",
        include_str!("final_remove_facts.rs"),
    ),
    ("fsops.rs", include_str!("fsops.rs")),
    ("held_copies.rs", include_str!("held_copies.rs")),
    ("journal.rs", include_str!("journal.rs")),
    ("lib.rs", include_str!("lib.rs")),
    ("lock.rs", include_str!("lock.rs")),
    ("longpath.rs", include_str!("longpath.rs")),
    ("object_archive.rs", include_str!("object_archive.rs")),
    ("object_security.rs", include_str!("object_security.rs")),
    ("progress.rs", include_str!("progress.rs")),
    ("purge.rs", include_str!("purge.rs")),
    ("quarantine.rs", include_str!("quarantine.rs")),
    ("recover.rs", include_str!("recover.rs")),
    ("recycle.rs", include_str!("recycle.rs")),
    ("restore.rs", include_str!("restore.rs")),
    ("review_delete.rs", include_str!("review_delete.rs")),
    ("state_machine.rs", include_str!("state_machine.rs")),
    (
        "bin/code-hangar-elevated.rs",
        include_str!("bin/code-hangar-elevated.rs"),
    ),
];

fn journal() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    crate::ensure_journal_schema(&conn).unwrap();
    // The one catalog table this crate reads (held_copies.rs, only when it is
    // there): the list of projects, as hangar-db creates it.
    conn.execute_batch(
        "CREATE TABLE scan_root (
           id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE,
           enabled INTEGER NOT NULL DEFAULT 1, last_scanned_at TEXT);",
    )
    .unwrap();
    conn
}

#[test]
fn every_mutation_sql_statement_prepares_against_the_journal_schema() {
    let conn = journal();
    let failures: Vec<String> = SOURCES
        .iter()
        .flat_map(|(file, source)| unpreparable(&conn, file, source))
        .collect();
    assert!(
        failures.is_empty(),
        "{} SQL statement(s) do not prepare:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The scan must keep seeing the permanent-delete paths; if a refactor hid
/// them (say, SQL moved behind a macro) this coverage would pass vacuously.
#[test]
fn the_scan_sees_the_permanent_delete_statements() {
    let count = |file: &str| {
        let (_, source) = SOURCES.iter().find(|(name, _)| *name == file).unwrap();
        production_sql(source).len()
    };
    for (file, at_least) in [
        ("final_remove.rs", 80),
        ("recover.rs", 75),
        ("recycle.rs", 30),
        ("restore.rs", 20),
        ("review_delete.rs", 15),
        ("purge.rs", 10),
        ("quarantine.rs", 8),
        ("journal.rs", 5),
        ("backup_delete.rs", 10),
    ] {
        let seen = count(file);
        assert!(
            seen >= at_least,
            "{file}: the SQL scan found only {seen} statement(s), expected at least {at_least}"
        );
    }
    let final_remove = SOURCES
        .iter()
        .find(|(name, _)| *name == "final_remove.rs")
        .unwrap()
        .1;
    assert!(production_sql(final_remove).iter().any(|literal| {
        literal
            .text
            .contains("INSERT INTO final_disposition_guardian(")
            && literal.text.contains("WHERE EXISTS(")
    }));
    // Test fixtures are not production SQL.
    assert!(!production_sql(final_remove)
        .iter()
        .any(|literal| literal.text.contains("'preview-test'")));
}

/// The scanner itself: it must flag the exact bug that shipped (the guardian
/// INSERT without its closing `)`), read every literal form, and leave test
/// fixtures and `format!` templates out of the prepare pass.
#[test]
fn the_scanner_catches_the_shipped_missing_parenthesis() {
    let source = concat!(
        "fn bind(conn: &Connection) {\n",
        "    let _c = '\"'; let _q = '\\''; let _l: &'static str = \"x\";\n",
        "    conn.execute(\n",
        "        \"INSERT INTO final_disposition_guardian(\n",
        "            batch_item_id, operation_id, state, created_at, updated_at\n",
        "         SELECT ?1, ?2, 'handle_bound', ?3, ?3\n",
        "         WHERE EXISTS(SELECT 1 FROM permanent_delete_batch_item WHERE id = ?1)\",\n",
        "        [],\n",
        "    );\n",
        "    conn.execute(r#\"UPDATE operation SET status = 'done' WHERE plan_json <> '\"'\"#, []);\n",
        "    conn.execute(\"SELECT id \\\n              FROM backup\", []);\n",
        "    conn.execute(&format!(\"SELECT COUNT(*) FROM {table}\"), []);\n",
        "}\n",
        "#[cfg(test)]\n",
        "mod tests {\n",
        "    fn f() { conn.execute(\"SELECT nope FROM missing_fixture_table\", []); }\n",
        "}\n",
        "#[cfg(all(test, windows))]\n",
        "fn g(a: [u8; 2]) { conn.execute(\"SELECT nope FROM another_missing\", []); }\n",
        "fn h() { conn.execute(\"SELECT id FROM quarantine_entry\", []); }\n",
    );
    let literals = production_sql(source);
    let texts: Vec<String> = literals
        .iter()
        .map(|literal| {
            literal
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    assert_eq!(literals.len(), 5, "{texts:?}");
    assert_eq!(literals[0].line, 4);
    assert_eq!(
        texts[1],
        "UPDATE operation SET status = 'done' WHERE plan_json <> '\"'"
    );
    assert_eq!(texts[2], "SELECT id FROM backup");
    assert!(literals[3].formatted);
    assert_eq!(texts[4], "SELECT id FROM quarantine_entry");
    assert_eq!(formatted_sql_lines(source), vec![13]);

    let failures = unpreparable(&journal(), "synthetic.rs", source);
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].starts_with("synthetic.rs:4:"),
        "{}",
        failures[0]
    );
    assert!(failures[0].contains("syntax error"), "{}", failures[0]);
}

/// `format!` SQL is only SQL once rendered, so each template is pinned here
/// and checked rendered by its own test. A new one fails this list until it
/// gets that check.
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
    assert_eq!(files, vec!["journal.rs", "journal.rs"], "{dynamic:?}");
}

/// journal.rs renders `PRAGMA table_info({table})` and
/// `ALTER TABLE {table} ADD COLUMN {column} {ty}`; both run on every
/// `ensure_journal_schema`, which `journal()` has just done twice over.
#[test]
fn journal_dynamic_sql_runs_on_every_schema_upgrade() {
    let conn = journal();
    crate::ensure_journal_schema(&conn).unwrap();
}
