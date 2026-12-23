//! Test-only: finds every SQL string literal in a Rust source file and
//! prepares it against a real schema.
//!
//! A statement that only the native, elevated or failure path runs can ship
//! with a syntax error no test notices: a missing `)` in the permanent-delete
//! guardian INSERT did exactly that. Preparing every literal makes SQLite
//! parse and resolve each one (tables, columns, functions) in CI, whether a
//! test executes it or not.
//!
//! The scanner is a small Rust lexer. It knows comments, char literals,
//! lifetimes, raw strings and escapes, and it leaves out items gated by
//! `#[cfg(test)]` / `#[cfg(all(test, ...))]` (test fixtures are run by their
//! own tests). A literal passed straight to `format!(` is reported apart,
//! because it is not SQL until it is rendered.
//!
//! hangar-api includes this same file with `#[path]`, so both crates share
//! one scanner.

use rusqlite::Connection;

/// One SQL-looking string literal found in a source file.
#[derive(Debug, Clone)]
pub struct SqlLiteral {
    /// 1-based line of the opening quote.
    pub line: usize,
    /// The decoded literal text, as the program would pass it to SQLite.
    pub text: String,
    /// The literal is the template of a `format!(` call.
    pub formatted: bool,
}

const SQL_KEYWORDS: &[&str] = &[
    "SELECT",
    "INSERT",
    "UPDATE",
    "DELETE",
    "WITH",
    "REPLACE",
    "CREATE",
    "DROP",
    "ALTER",
    "PRAGMA",
    "BEGIN",
    "SAVEPOINT",
    "RELEASE",
    "ROLLBACK",
    "COMMIT",
];

fn looks_like_sql(text: &str) -> bool {
    let trimmed = text.trim_start();
    SQL_KEYWORDS.iter().any(|keyword| {
        trimmed.starts_with(keyword)
            && trimmed[keyword.len()..]
                .chars()
                .next()
                .is_none_or(|next| next.is_whitespace() || next == '(' || next == ';')
    })
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Decodes the body of a normal (non-raw) Rust string literal.
fn decode_escapes(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('0') => out.push('\0'),
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('\'') => out.push('\''),
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                if let Ok(value) = u8::from_str_radix(&hex, 16) {
                    out.push(char::from(value));
                }
            }
            Some('u') => {
                let mut hex = String::new();
                for next in chars.by_ref() {
                    match next {
                        '{' => {}
                        '}' => break,
                        digit => hex.push(digit),
                    }
                }
                if let Some(value) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(value);
                }
            }
            // A line continuation drops the newline and the next line's indent.
            Some('\n') | Some('\r') => {
                while chars.peek().is_some_and(|next| next.is_whitespace()) {
                    chars.next();
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Every string literal outside `#[cfg(test)]` items that reads as SQL.
pub fn production_sql(source: &str) -> Vec<SqlLiteral> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut found = Vec::new();
    let mut i = 0;
    let mut line = 1;
    // Nesting of () [] {} together; a test-gated item ends when its body
    // closes or, for a body-less item, at the `;`/`,` at its own depth.
    let mut depth: i64 = 0;
    let mut pending_test_item: Option<i64> = None;
    let mut skipping_until: Option<i64> = None;

    let count_lines =
        |from: usize, to: usize| bytes[from..to].iter().filter(|b| **b == b'\n').count();

    while i < len {
        let byte = bytes[i];
        // Comments.
        if byte == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if byte == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            let mut nesting = 0;
            while i < len {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    nesting += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    nesting -= 1;
                    i += 2;
                    if nesting == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            line += count_lines(start, i);
            continue;
        }
        // Attributes: note a test-only gate on the next item.
        if byte == b'#' && i + 1 < len && bytes[i + 1] == b'[' {
            let start = i;
            let mut nesting = 0;
            while i < len {
                match bytes[i] {
                    b'[' => nesting += 1,
                    b']' => {
                        nesting -= 1;
                        if nesting == 0 {
                            i += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let attribute: String = source[start..i]
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            if skipping_until.is_none()
                && (attribute == "#[cfg(test)]" || attribute.starts_with("#[cfg(all(test,"))
            {
                pending_test_item = Some(depth);
            }
            line += count_lines(start, i);
            continue;
        }
        // Raw strings: r"..", r#".."#, br"..".
        let raw_start = if byte == b'b' && i + 1 < len && bytes[i + 1] == b'r' {
            Some(i + 2)
        } else if byte == b'r' {
            Some(i + 1)
        } else {
            None
        };
        if let Some(after_r) = raw_start {
            let preceded_by_ident = i > 0 && is_ident_byte(bytes[i - 1]);
            let mut hashes = 0;
            while after_r + hashes < len && bytes[after_r + hashes] == b'#' {
                hashes += 1;
            }
            if !preceded_by_ident && after_r + hashes < len && bytes[after_r + hashes] == b'"' {
                let body_start = after_r + hashes + 1;
                let closing = format!("\"{}", "#".repeat(hashes));
                let body_end = source[body_start..]
                    .find(&closing)
                    .map(|offset| body_start + offset)
                    .unwrap_or(len);
                let text = source[body_start..body_end].to_string();
                record(&mut found, source, i, line, text, skipping_until.is_some());
                line += count_lines(i, body_end);
                i = (body_end + closing.len()).min(len);
                continue;
            }
        }
        // Normal and byte strings.
        if byte == b'"' {
            let body_start = i + 1;
            let mut j = body_start;
            while j < len && bytes[j] != b'"' {
                j += if bytes[j] == b'\\' { 2 } else { 1 };
            }
            let text = decode_escapes(&source[body_start..j.min(len)]);
            record(&mut found, source, i, line, text, skipping_until.is_some());
            line += count_lines(i, j.min(len));
            i = j + 1;
            continue;
        }
        // Char literals ('x', '\n', '"', '…') versus lifetimes ('a).
        if byte == b'\'' {
            if i + 1 < len && bytes[i + 1] == b'\\' {
                // Skip the escaped character itself so '\'' closes correctly.
                let mut j = i + 3;
                while j < len && j < i + 14 && bytes[j] != b'\'' {
                    j += 1;
                }
                i = j + 1;
                continue;
            }
            if let Some(ch) = source[i + 1..].chars().next() {
                let after = i + 1 + ch.len_utf8();
                if after < len && bytes[after] == b'\'' {
                    i = after + 1;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        if skipping_until.is_none() {
            if let Some(item_depth) = pending_test_item {
                match byte {
                    b'{' if depth == item_depth => {
                        skipping_until = Some(item_depth);
                        pending_test_item = None;
                    }
                    b';' | b',' if depth == item_depth => pending_test_item = None,
                    b')' | b']' | b'}' if depth == item_depth => pending_test_item = None,
                    _ => {}
                }
            }
        }
        match byte {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => {
                depth -= 1;
                if byte == b'}' && skipping_until == Some(depth) {
                    skipping_until = None;
                }
            }
            b'\n' => line += 1,
            _ => {}
        }
        i += 1;
    }
    found
}

fn record(
    found: &mut Vec<SqlLiteral>,
    source: &str,
    quote_at: usize,
    line: usize,
    text: String,
    in_test_item: bool,
) {
    if in_test_item || !looks_like_sql(&text) {
        return;
    }
    let formatted = source[..quote_at].trim_end().ends_with("format!(");
    found.push(SqlLiteral {
        line,
        text,
        formatted,
    });
}

/// Prepares every non-`format!` literal of `source` on `conn` and returns one
/// line per statement SQLite refuses. Multi-statement batches run inside a
/// savepoint that is always rolled back, so the schema is left untouched.
pub fn unpreparable(conn: &Connection, file: &str, source: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for literal in production_sql(source) {
        if literal.formatted {
            continue;
        }
        let outcome = match conn.prepare(&literal.text) {
            Ok(_) => Ok(()),
            Err(rusqlite::Error::MultipleStatement) => conn
                .execute_batch("SAVEPOINT sql_literal_check")
                .and_then(|()| {
                    let result = conn.execute_batch(&literal.text);
                    conn.execute_batch("ROLLBACK TO sql_literal_check; RELEASE sql_literal_check")?;
                    result
                }),
            Err(error) => Err(error),
        };
        if let Err(error) = outcome {
            failures.push(format!(
                "{file}:{}: {error}\n    {}",
                literal.line,
                literal
                    .text
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            ));
        }
    }
    failures
}

/// The lines of the `format!` SQL templates of `source`, so a test can pin
/// the list and a new dynamic statement gets its own rendered check.
pub fn formatted_sql_lines(source: &str) -> Vec<usize> {
    production_sql(source)
        .into_iter()
        .filter(|literal| literal.formatted)
        .map(|literal| literal.line)
        .collect()
}
