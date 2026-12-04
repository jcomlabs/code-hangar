//! Line-aware secret masking, the first pass of `redact_secrets` (the one masking the person's
//! conversation previews, change sets, check output and old-copy comparisons use, and what an
//! AI app reads through them). It masks what the word-by-word pass can't see:
//!
//! - the whole body of a private-key block (`-----BEGIN ... PRIVATE KEY-----` to its END line,
//!   also when written on one line with `\n` escapes);
//! - the password in a connection string (`scheme://user:password@host`);
//! - the value of a key-like name written `name = value`, `name: value`, `"name": "value"`,
//!   `name => value` or `name := value`, whatever the value looks like, quoted or not.
//!
//! False positives are kept low: a key-like word only counts when an assignment follows it,
//! an unquoted `name: value` must start its line (YAML, headers) and be the last word there,
//! and references (`$TOKEN`, `${SECRET}`, `{{ secrets.X }}`, `%PASSWORD%`), calls, indexing
//! and `null`/`true`/`false` are left alone. So is code that only names a secret: a type
//! annotation (`password: string;`), an environment lookup (`process.env.API_KEY`) and an
//! identifier (`token: token,`, `f(password=password)`).

pub const MASK: &str = "«redacted»";

/// Mask private-key blocks, connection-string passwords and key-like assignments. Returns the
/// text and how many secrets were masked. Line endings are kept, so line numbers stay.
pub fn mask_structured_secrets(input: &str) -> (String, u32) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0u32;
    let mut in_key_block = false;
    // A YAML block value of a key-like name (`password: |`): the indent of its name's line.
    let mut yaml_block: Option<usize> = None;
    for raw_line in input.split_inclusive('\n') {
        let (line, ending) = split_line_ending(raw_line);
        if let Some(name_indent) = yaml_block {
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if line.trim().is_empty() {
                out.push_str(line);
                out.push_str(ending);
                continue;
            }
            if indent > name_indent {
                out.push_str(&line[..indent]);
                out.push_str(MASK);
                out.push_str(ending);
                continue;
            }
            yaml_block = None;
        }
        if in_key_block {
            if line.contains("-----END") {
                in_key_block = false;
                out.push_str(MASK);
                out.push_str(ending);
                continue;
            }
            if key_block_body_line(line) {
                out.push_str(MASK);
                out.push_str(ending);
                continue;
            }
            // Not a key line after all: the block ended without its END line.
            in_key_block = false;
        }
        if let Some((masked, opens_block)) = mask_key_block_start(line) {
            count += 1;
            in_key_block = opens_block;
            out.push_str(&masked);
            out.push_str(ending);
            continue;
        }
        // A PuTTY key file (.ppk): the private lines that follow, and its check value.
        let trimmed = line.trim_start();
        if trimmed.starts_with("Private-Lines:") {
            count += 1;
            in_key_block = true;
            out.push_str(line);
            out.push_str(ending);
            continue;
        }
        if let Some(rest) = ["Private-MAC:", "Private-Hash:"]
            .iter()
            .find_map(|label| trimmed.strip_prefix(label))
        {
            if !rest.trim().is_empty() {
                count += 1;
                out.push_str(&line[..line.len() - rest.len()]);
                out.push(' ');
                out.push_str(MASK);
                out.push_str(ending);
                continue;
            }
        }
        if let Some(name_indent) = yaml_block_start(line) {
            count += 1;
            yaml_block = Some(name_indent);
            out.push_str(line);
            out.push_str(ending);
            continue;
        }
        let (line, connection) = mask_connection_passwords(line);
        let (line, assigned) = mask_assignments(&line);
        count += connection + assigned;
        out.push_str(&line);
        out.push_str(ending);
    }
    (out, count)
}

fn split_line_ending(line: &str) -> (&str, &str) {
    let content = line.trim_end_matches(['\n', '\r']);
    (content, &line[content.len()..])
}

/// `password: |` (or `>`, `|-`, `>+2`, `!vault |`, a comment after it) with a key-like name:
/// the YAML block value is the more-indented lines that follow. The line's indent, if so.
fn yaml_block_start(line: &str) -> Option<usize> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = line[indent..].strip_prefix("- ").unwrap_or(&line[indent..]);
    let rest = rest.trim_start();
    let (name, after) = match rest.chars().next()? {
        quote @ ('"' | '\'') => {
            let close = rest[1..].find(quote)? + 1;
            (&rest[1..close], &rest[close + 1..])
        }
        _ => {
            let end = rest.find(|c: char| !name_char(c)).unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        }
    };
    let value = after.trim_start().strip_prefix(':')?.trim();
    let value = value.split(" #").next().unwrap_or(value).trim();
    // An optional tag first (`!vault |`).
    let value = match value.strip_prefix('!') {
        Some(tagged) => tagged.split_once(' ')?.1.trim(),
        None => value,
    };
    let indicator = value.strip_prefix(['|', '>'])?;
    let indicator_ok = indicator.len() <= 2
        && indicator
            .chars()
            .all(|c| matches!(c, '+' | '-') || c.is_ascii_digit());
    (indicator_ok && key_like_name(name)).then_some(indent)
}

/// Whether a private-key block (PEM, OpenSSH or PGP) starts on this line.
pub fn opens_private_key_block(line: &str) -> bool {
    key_block_begin(line).is_some()
}

/// A line inside a key block: base64 text, the block's own headers, or nothing.
fn key_block_body_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty()
        || [
            "Proc-Type:",
            "DEK-Info:",
            "Comment:",
            "Version:",
            "Hash:",
            "Charset:",
            "MessageID:",
        ]
        .iter()
        .any(|header| trimmed.starts_with(header))
        || trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '"' | ',' | '\\'))
}

/// Where a private-key BEGIN marker starts in this line, and where its marker ends.
fn key_block_begin(line: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    while let Some(found) = line[from..].find("-----BEGIN ") {
        let start = from + found;
        let label_start = start + "-----BEGIN ".len();
        if let Some(close) = line[label_start..].find("-----") {
            let label = &line[label_start..label_start + close];
            if label.ends_with("PRIVATE KEY") || label.ends_with("PRIVATE KEY BLOCK") {
                return Some((start, label_start + close + "-----".len()));
            }
        }
        from = label_start;
    }
    None
}

/// Mask a private-key block that starts on this line: up to its END marker when that is on the
/// same line (a key written with `\n` escapes), otherwise to the end of the line, and the
/// lines after it are the block's (the bool).
fn mask_key_block_start(line: &str) -> Option<(String, bool)> {
    let (start, marker_end) = key_block_begin(line)?;
    let rest = &line[marker_end..];
    if let Some(end) = rest.find("-----END") {
        let after_end = &rest[end + "-----END".len()..];
        let close = after_end
            .find("-----")
            .map(|close| close + "-----".len())
            .unwrap_or(after_end.len());
        let tail = &after_end[close..];
        return Some((format!("{}{MASK}{tail}", &line[..start]), false));
    }
    Some((format!("{}{MASK}", &line[..start]), true))
}

/// `scheme://user:password@host`: the password is masked, the rest stays readable.
fn mask_connection_passwords(line: &str) -> (String, u32) {
    if !line.contains("://") {
        return (line.to_string(), 0);
    }
    let mut out = String::with_capacity(line.len());
    let mut count = 0;
    let mut rest = line;
    while let Some(found) = rest.find("://") {
        let scheme_ok = rest[..found]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric());
        let after = &rest[found + 3..];
        let authority_end = after
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`' | '<' | '>'))
            .unwrap_or(after.len());
        let mut authority_end = authority_end;
        // A password holding `/` (`user:pa/ss@host`): the authority runs to the `@` after it,
        // when the user name has no `/` and what follows the colon isn't a port and path.
        if scheme_ok && !after[..authority_end].contains('@') {
            let word_end = after
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>'))
                .unwrap_or(after.len());
            let word = &after[..word_end];
            if let Some(colon) = word.find(':') {
                if let Some(at) = word[colon..].find('@').map(|at| colon + at) {
                    let user = &word[..colon];
                    let password = &word[colon + 1..at];
                    let port_and_path = password
                        .split('/')
                        .next()
                        .is_some_and(|port| port.chars().all(|c| c.is_ascii_digit()));
                    if !user.contains('/') && !password.is_empty() && !port_and_path {
                        authority_end = at + word[at..].find('/').unwrap_or(word.len() - at);
                    }
                }
            }
        }
        let authority = &after[..authority_end];
        let masked = scheme_ok
            .then(|| authority.rfind('@'))
            .flatten()
            .and_then(|at| {
                let user_info = &authority[..at];
                let colon = user_info.find(':')?;
                let password = &user_info[colon + 1..];
                (!password.is_empty() && password != MASK)
                    .then(|| format!("{}:{MASK}{}", &user_info[..colon], &authority[at..]))
            });
        out.push_str(&rest[..found + 3]);
        match masked {
            Some(masked) => {
                out.push_str(&masked);
                count += 1;
            }
            None => out.push_str(authority),
        }
        rest = &after[authority_end..];
    }
    out.push_str(rest);
    (out, count)
}

/// Names whose value is a secret: exact words, endings any case, and `*_KEY` written as an
/// environment variable (upper case).
pub fn key_like_name(name: &str) -> bool {
    // `spring.datasource.password`, `config.apiKey`: the last part names it.
    let name = name.rsplit('.').next().unwrap_or(name);
    if name.is_empty() {
        return false;
    }
    let mut snake = String::with_capacity(name.len() + 4);
    let mut previous_lower = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && previous_lower {
            snake.push('_');
        }
        previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        snake.push(if c == '-' {
            '_'
        } else {
            c.to_ascii_lowercase()
        });
    }
    const EXACT: &[&str] = &[
        "password",
        "passwd",
        "pwd",
        "secret",
        "token",
        "api_key",
        "apikey",
        "auth",
        "credential",
        "credentials",
        "private_key",
        "access_key",
        "secret_key",
        "client_secret",
        "authorization",
        "access_token",
        "refresh_token",
        "session_token",
        "api_token",
        "auth_token",
        "bearer_token",
        "id_token",
        "passphrase",
        "pgpassword",
        "secret_key_base",
        // .npmrc
        "_auth",
        // kubeconfig
        "client_key",
        "client_key_data",
        "client_certificate_data",
    ];
    const ENDINGS: &[&str] = &[
        "_password",
        "_passwd",
        "_pwd",
        "_secret",
        "_token",
        "_api_key",
        "_apikey",
        "_access_key",
        "_private_key",
        "_secret_key",
        "_credential",
        "_credentials",
        "_passphrase",
    ];
    if EXACT.contains(&snake.as_str()) || ENDINGS.iter().any(|end| snake.ends_with(end)) {
        return true;
    }
    // `OPENAI_API_KEY`, `STRIPE_KEY`, `DB_PASS`: an environment-style name. Not a public key.
    let env_style = name
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && name.chars().any(|c| c.is_ascii_uppercase());
    env_style
        && ((snake.ends_with("_key") && !snake.ends_with("public_key")) || snake.ends_with("_pass"))
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// A value that only refers to a secret kept elsewhere, or isn't one: a reference, a YAML
/// tag on a value that follows (`!Ref Name`), a placeholder (`<your key>`), a call or an
/// index (`get_token()`, `os.environ["X"]`), a structure, or `null`/`true`/`false`. A value
/// that merely starts with `!`, `@`, `*`, `&` or `<`, or holds a bracket, is still a secret.
/// `rest` is what follows the value's first word on the line.
fn unquoted_value_is_reference(value: &str, rest: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let tag_on_next_word = value.starts_with('!') && !assignment_ends(rest);
    value.is_empty()
        || value == MASK
        || value.starts_with(['$', '{', '%', '[', '(', '|', '>'])
        || value.starts_with("!!")
        || value == "!"
        || tag_on_next_word
        || (value.starts_with('<') && (value.ends_with('>') || rest.contains('>')))
        || is_call_or_index(value, rest)
        || matches!(
            lower.as_str(),
            "null" | "none" | "nil" | "true" | "false" | "undefined" | "\"\"" | "''"
        )
}

/// `name(...)` or `name[...]`: an identifier straight before the bracket, closed later on the
/// line. `pa(ss` is not one.
fn is_call_or_index(value: &str, rest: &str) -> bool {
    let Some(open) = value.find(['(', '[']) else {
        return false;
    };
    // A Rust macro (`vec![..]`, `format!(..)`) counts as a call.
    let name = value[..open].strip_suffix('!').unwrap_or(&value[..open]);
    let closing = if value.as_bytes()[open] == b'(' {
        ')'
    } else {
        ']'
    };
    let identifier = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':'));
    identifier && (value[open + 1..].contains(closing) || rest.contains(closing))
}

/// An unquoted value that is code naming a secret kept elsewhere, not the secret itself: a
/// type annotation (`password: string;`, `token: Option<String>,`), an environment lookup
/// (`apiKey: process.env.API_KEY,`), or a plain identifier (`token: token,`,
/// `f(password=password)`, `{ apiKey: key, }`). The value starts at `v`, its first word ends at
/// `e`. A literal value in a `.env`, YAML or ini file (`password = hunter2`, `Password=pw;` in a
/// connection string) still reads as a secret.
fn unquoted_value_is_code(name: &str, line: &str, v: usize, e: usize, colon: bool) -> bool {
    let word = &line[v..e];
    if colon && is_type_annotation(type_text(&line[v..])) {
        return true;
    }
    if is_env_lookup(word) {
        return true;
    }
    if !is_plain_identifier(word) {
        return false;
    }
    let last = word.rsplit('.').next().unwrap_or(word);
    if same_name(last, name) {
        return true;
    }
    // `API_KEY=abc,` starting its line is a `.env` value, whatever follows it.
    let before = &line[..v];
    let env_file_line = before
        .strip_suffix('=')
        .and_then(|before| before.strip_suffix(name))
        .is_some_and(|prefix| matches!(prefix.trim(), "" | "export" | "set"));
    if env_file_line {
        return false;
    }
    let after = &line[e..];
    let next_is_break = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    if let Some(rest) = after.strip_prefix(',') {
        // An argument or a field of an object literal; `password: abc,def` is one value.
        return next_is_break(rest);
    }
    if after.starts_with(')') {
        // A keyword argument (`f(password=password)`).
        return true;
    }
    if after.starts_with(';') {
        // A statement (`const token = savedToken;`), not `Password=pw;` in a connection
        // string: code spaces its `=` or writes `:`. An ini comment (`password = pw ; note`)
        // doesn't touch the word.
        return before.ends_with([' ', '\t']) || !before.ends_with('=');
    }
    false
}

/// What may be a type after `name:`: up to a `,`, `;`, `)`, `=`, `{` or comment outside `<>`
/// and `[]`.
fn type_text(rest: &str) -> &str {
    let mut depth = 0i32;
    let bytes = rest.as_bytes();
    let mut end = rest.len();
    for (index, &byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'[' => depth += 1,
            b'>' | b']' => depth -= 1,
            b',' | b';' | b')' | b'=' | b'{' if depth <= 0 => {
                end = index;
                break;
            }
            b'#' if depth <= 0 => {
                end = index;
                break;
            }
            b'/' if depth <= 0 && rest[index..].starts_with("//") => {
                end = index;
                break;
            }
            _ => {}
        }
    }
    rest[..end].trim()
}

/// `string`, `string | null`, `Option<String>`, `&str`, `&'a str`, `number[]`.
fn is_type_annotation(text: &str) -> bool {
    !text.is_empty() && text.split('|').all(|part| is_type(part.trim()))
}

fn is_type(part: &str) -> bool {
    let mut part = part.trim();
    while let Some(inner) = part.strip_suffix("[]") {
        part = inner.trim_end();
    }
    if let Some(reference) = part.strip_prefix('&') {
        let mut reference = reference.trim_start();
        if let Some(lifetime) = reference.strip_prefix('\'') {
            let Some((_, rest)) = lifetime.split_once(' ') else {
                return false;
            };
            reference = rest.trim_start();
        }
        let reference = reference.strip_prefix("mut ").unwrap_or(reference);
        return is_type(reference);
    }
    if let Some(open) = part.find('<') {
        let Some(inner) = part[open + 1..].strip_suffix('>') else {
            return false;
        };
        let outer = &part[..open];
        return matches!(
            outer,
            "Option" | "Vec" | "Array" | "Box" | "Promise" | "Arc" | "Rc" | "Readonly"
        ) && !inner.contains(',')
            && is_type_annotation(inner);
    }
    matches!(
        part,
        "string"
            | "number"
            | "boolean"
            | "any"
            | "unknown"
            | "null"
            | "undefined"
            | "String"
            | "str"
            | "int"
            | "bool"
            | "None"
    )
}

/// `process.env.X`, `process.env["X"]`, `import.meta.env.X`, `Deno.env.get(..)`, `ENV["X"]`.
/// `os.environ[...]`, `os.getenv(...)`, `env::var(...)`, `$env:X`, `${X}` and `%X%` are already
/// calls, indexes or references.
fn is_env_lookup(word: &str) -> bool {
    [
        "process.env.",
        "process.env[",
        "import.meta.env.",
        "Deno.env.",
        "ENV[",
    ]
    .iter()
    .any(|prefix| word.starts_with(prefix) && word.len() > prefix.len())
}

/// `token`, `savedToken`, `self.password`, `config.api_key`: an identifier, maybe dotted.
fn is_plain_identifier(word: &str) -> bool {
    !word.is_empty()
        && word.split('.').all(|segment| {
            segment
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// `apiKey` and `api_key`, `TOKEN` and `token`: the same name.
fn same_name(a: &str, b: &str) -> bool {
    let fold = |s: &str| {
        let s = s.rsplit('.').next().unwrap_or(s);
        s.chars()
            .filter(|c| *c != '_' && *c != '-')
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>()
    };
    let a = fold(a);
    !a.is_empty() && a == fold(b)
}

/// The most words an unquoted value of a key-like name may have and still be masked whole
/// (`password = correct horse battery staple`); a longer one reads as prose.
const MOST_VALUE_WORDS: usize = 6;

/// Where an unquoted multi-word value starting at `start` ends: the end of the line, before
/// a trailing comment and a closing `;` or `,`.
fn multi_word_value_end(line: &str, start: usize) -> usize {
    let tail = &line[start..];
    let comment = [" #", " //", "\t#"]
        .iter()
        .filter_map(|marker| tail.find(marker))
        .min()
        .unwrap_or(tail.len());
    start
        + tail[..comment]
            .trim_end_matches([' ', '\t', ';', ','])
            .len()
}

/// A multi-word value that reads as code or prose rather than a secret.
fn multi_word_value_is_code(value: &str) -> bool {
    let words = value.split_whitespace().count();
    words > MOST_VALUE_WORDS
        || value.contains("${")
        || value.contains("{{")
        || value.contains(" = ")
        || value.contains("==")
        || value.contains(" if ")
        || value.contains(" + ")
        || value
            .split_whitespace()
            .any(|word| unquoted_value_is_reference(word, "") || word.starts_with('$'))
        || value.split_whitespace().enumerate().any(|(index, word)| {
            // `hash(input) + salt`, `a or b`: code.
            is_call_or_index(word, &value[value.find(word).unwrap_or(0)..])
                || (index > 0 && matches!(word, "or" | "and" | "||" | "&&" | "?" | ":"))
        })
}

/// Whether what follows an unquoted value ends the assignment (end of line, a comment, the next
/// field), rather than prose going on.
fn assignment_ends(rest: &str) -> bool {
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with(['#', '/', ';', ',', '}', ')', ']', '&', '|', '"', '\''])
}

/// Mask the value of every `name = value` (and `:`, `=>`, `:=`) with a key-like name.
fn mask_assignments(line: &str) -> (String, u32) {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut count = 0;
    let mut copied = 0;
    let mut i = 0;
    while i < line.len() {
        let c = bytes[i] as char;
        let starts_name =
            name_char(c) && c != '.' && c != '-' && (i == 0 || !name_char(bytes[i - 1] as char));
        if !starts_name {
            i += 1;
            continue;
        }
        let name_start = i;
        let mut j = i;
        while j < line.len() && name_char(bytes[j] as char) {
            j += 1;
        }
        let name = &line[name_start..j];
        let quote_before = name_start > 0 && matches!(bytes[name_start - 1], b'"' | b'\'' | b'`');
        let mut k = j;
        if quote_before && k < line.len() && bytes[k] == bytes[name_start - 1] {
            k += 1;
        }
        while k < line.len() && matches!(bytes[k], b' ' | b'\t') {
            k += 1;
        }
        let separator = if line[k..].starts_with("=>") || line[k..].starts_with(":=") {
            Some(2)
        } else if line[k..].starts_with("==") || line[k..].starts_with("://") {
            None
        } else if k < line.len() && matches!(bytes[k], b'=' | b':') {
            Some(1)
        } else {
            None
        };
        let Some(separator_len) = separator else {
            i = j;
            continue;
        };
        if !key_like_name(name) {
            i = j;
            continue;
        }
        let colon = bytes[k] == b':' && separator_len == 1;
        let mut v = k + separator_len;
        while v < line.len() && matches!(bytes[v], b' ' | b'\t') {
            v += 1;
        }
        if v >= line.len() {
            i = j;
            continue;
        }
        let open = bytes[v];
        let (value_start, value_end, next) = if matches!(open, b'"' | b'\'' | b'`') {
            // Quoted: everything up to the closing quote (escapes skipped), or the line's end.
            let mut e = v + 1;
            while e < line.len() && bytes[e] != open {
                if bytes[e] == b'\\' {
                    e += 1;
                }
                e += 1;
            }
            let e = e.min(line.len());
            (v + 1, e, (e + 1).min(line.len()))
        } else {
            // A YAML or header line (`token: value`): only at the start of the line, unless
            // the name is quoted (JSON).
            if colon && !quote_before {
                let before = line[..name_start].trim_start_matches([' ', '\t']);
                let before = before.strip_prefix('-').unwrap_or(before).trim();
                if !before.is_empty() && before != "export" {
                    i = j;
                    continue;
                }
            }
            let mut e = v;
            while e < line.len()
                && !matches!(bytes[e], b' ' | b'\t' | b',' | b';' | b'}' | b')' | b']')
            {
                e += 1;
            }
            let word = &line[v..e];
            if unquoted_value_is_code(name, line, v, e, colon) {
                i = j;
                continue;
            }
            // `Authorization: Bearer xyz`: the credential is the next word.
            if matches!(
                word.to_ascii_lowercase().as_str(),
                "bearer" | "basic" | "token"
            ) {
                let mut s = e;
                while s < line.len() && matches!(bytes[s], b' ' | b'\t') {
                    s += 1;
                }
                let mut t = s;
                while t < line.len()
                    && !matches!(bytes[t], b' ' | b'\t' | b',' | b';' | b'"' | b'\'')
                {
                    t += 1;
                }
                (s, t, t)
            } else if word.len() > 1 && word.starts_with('&') && !assignment_ends(&line[e..]) {
                // `password: &anchor value`: the value follows the YAML anchor.
                let s = e + (line[e..].len() - line[e..].trim_start_matches([' ', '\t']).len());
                let end = multi_word_value_end(line, s);
                if end <= s || multi_word_value_is_code(&line[s..end]) {
                    i = j;
                    continue;
                }
                (s, end, end)
            } else if unquoted_value_is_reference(word, &line[e..]) {
                i = j;
                continue;
            } else if assignment_ends(&line[e..]) {
                (v, e, e)
            } else {
                // `password = correct horse battery staple`: the rest of the line.
                let end = multi_word_value_end(line, v);
                if end <= v || multi_word_value_is_code(&line[v..end]) {
                    i = j;
                    continue;
                }
                (v, end, end)
            }
        };
        let value = &line[value_start..value_end];
        let reference = value.starts_with('$')
            || value.starts_with("{{")
            || (value.starts_with('%') && value.ends_with('%') && value.len() > 1);
        if value.is_empty() || value == MASK || reference {
            i = next.max(j);
            continue;
        }
        out.push_str(&line[copied..value_start]);
        out.push_str(MASK);
        copied = value_end;
        count += 1;
        i = next.max(value_end).max(j);
    }
    out.push_str(&line[copied..]);
    (out, count)
}

/// Mask high-confidence secrets in free text while preserving paths, hashes and
/// normal prose. Returns the redacted text and how many tokens were masked.
/// First the line-aware pass (private-key blocks, connection-string passwords,
/// `name = value` assignments of key-like names), then the word-by-word pass.
pub fn redact_secrets(input: &str) -> (String, u32) {
    let (structured, structured_count) = mask_structured_secrets(input);
    let (out, count) = redact_secret_words(&structured);
    (out, count + structured_count)
}

/// The word-by-word pass: tokens that look like keys, `key=value` written as one word, and
/// the credential after `Bearer` and similar.
pub fn redact_secret_words(input: &str) -> (String, u32) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0u32;
    let bytes = input.as_bytes();
    let mut start = 0usize;
    let mut prev_token_key = false;
    // `api_key = abc123` inside prose (a conversation line): the key name, a separate
    // `=` or `:`, then the value. The line-aware pass leaves it when more words follow.
    let mut assigned_key = false;
    let mut i = 0usize;
    while i <= input.len() {
        let at_ws = i == input.len() || bytes[i].is_ascii_whitespace();
        if at_ws {
            if start < i {
                let token = &input[start..i];
                let (mut rendered, mut masked) = redact_one_token(token, prev_token_key);
                if !masked && assigned_key && assigned_value_like(token) {
                    rendered = mask_token(token);
                    masked = true;
                }
                out.push_str(&rendered);
                if masked {
                    count += 1;
                }
                assigned_key = prev_token_key && matches!(token, "=" | ":" | ":=" | "=>");
                prev_token_key = is_secret_key_token(token);
            }
            if i < input.len() {
                out.push(bytes[i] as char);
            }
            start = i + 1;
        }
        i += 1;
    }
    (out, count)
}

fn redact_one_token(token: &str, prev_token_key: bool) -> (String, bool) {
    // A bare secret token (API key, JWT, PEM header, ...).
    if looks_like_secret(token) {
        return (mask_token(token), true);
    }
    // `key=value` or `key:value` collapsed into one token.
    if let Some((key, sep, value)) = split_key_value(token) {
        if !value.is_empty()
            && (looks_like_secret(value) || (is_secret_key_token(key) && credential_like(value)))
        {
            return (format!("{key}{sep}{}", mask_token(value)), true);
        }
    }
    // A value that follows a separate sensitive key token (e.g. `Bearer xxxx`).
    if prev_token_key && credential_like(token) {
        return (mask_token(token), true);
    }
    (token.to_string(), false)
}

fn split_key_value(token: &str) -> Option<(&str, char, &str)> {
    if let Some(idx) = token.find('=') {
        return Some((&token[..idx], '=', &token[idx + 1..]));
    }
    if let Some(idx) = token.find(':') {
        let after = &token[idx + 1..];
        // Skip URL schemes (https://) and Windows drive letters (C:\, C:/).
        if after.starts_with('/') || after.starts_with('\\') {
            return None;
        }
        return Some((&token[..idx], ':', after));
    }
    None
}

fn redaction_trim(token: &str) -> &str {
    token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | ',' | ';' | ':' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
        )
    })
}

fn mask_token(token: &str) -> String {
    let trimmed = redaction_trim(token);
    if trimmed.is_empty() || trimmed == token {
        "«redacted»".to_string()
    } else {
        token.replacen(trimmed, "«redacted»", 1)
    }
}

fn looks_like_secret(token: &str) -> bool {
    let s = redaction_trim(token);
    // PEM markers must be tested BEFORE the length guard: the trimmed token "-----BEGIN" is only
    // 10 chars, so the `len() < 12` gate below would otherwise skip it and leave the highest-
    // signal secret of all — a private key block — rendered in full.
    if s.starts_with("-----BEGIN") {
        return true;
    }
    if s.len() < 12 {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "sk-ant",
        "sk-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxs-",
        "xoxr-",
        "xapp-",
        "glpat-",
        "gsk_",
        "aiza",
        "ya29.",
    ];
    let lower = s.to_ascii_lowercase();
    if PREFIXES.iter().any(|prefix| lower.starts_with(prefix))
        && s.chars().filter(|c| c.is_ascii_alphanumeric()).count() >= 12
    {
        return true;
    }
    // Prefixes that also start ordinary words (`npm_config_cache`, `hf_hub`): only with the
    // key's own shape, a long run of letters and digits after the prefix.
    const SHAPED_PREFIXES: &[(&str, usize)] = &[
        ("sk_live_", 16),
        ("sk_test_", 16),
        ("rk_live_", 16),
        ("rk_test_", 16),
        ("pk_live_", 16),
        ("npm_", 30),
        ("hf_", 30),
    ];
    if SHAPED_PREFIXES.iter().any(|(prefix, body)| {
        s.strip_prefix(prefix).is_some_and(|rest| {
            rest.len() >= *body && rest.chars().all(|c| c.is_ascii_alphanumeric())
        })
    }) {
        return true;
    }
    // SendGrid: `SG.` and two long parts.
    if let Some(rest) = s.strip_prefix("SG.") {
        let parts: Vec<&str> = rest.split('.').collect();
        if parts.len() == 2
            && parts.iter().all(|part| {
                part.len() >= 16
                    && part
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            })
        {
            return true;
        }
    }
    if (s.starts_with("AKIA") || s.starts_with("ASIA"))
        && s.len() >= 20
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return true;
    }
    is_jwt(s)
}

fn is_jwt(s: &str) -> bool {
    if !s.starts_with("eyJ") {
        return false;
    }
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            p.len() >= 8
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })
}

fn is_secret_key_token(token: &str) -> bool {
    let core: String = token
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    matches!(
        core.to_ascii_lowercase().as_str(),
        "password"
            | "passwd"
            | "secret"
            | "token"
            | "apikey"
            | "api_key"
            | "accesskey"
            | "access_key"
            | "client_secret"
            | "authorization"
            | "bearer"
            | "private_key"
            | "secret_key"
            | "session_token"
            | "refresh_token"
            | "access_token"
            | "api_token"
            | "auth_token"
            | "codehangar_mcp_token"
    )
}

/// The value of `api_key = <value>`: shorter than a bare credential, but still a mix of
/// letters and digits (so `password = string` and `token = null` stay readable).
fn assigned_value_like(token: &str) -> bool {
    let value = redaction_trim(token);
    value.len() >= 6
        && !value.contains('/')
        && !value.contains('\\')
        && value.chars().any(|c| c.is_ascii_digit())
        && value.chars().any(|c| c.is_ascii_alphabetic())
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '=' | '~'))
}

fn credential_like(token: &str) -> bool {
    let value = redaction_trim(token);
    if value.len() < 12 || value.contains('/') || value.contains('\\') || value.contains("..") {
        return false;
    }
    let has_digit = value.chars().any(|c| c.is_ascii_digit());
    let has_alpha = value.chars().any(|c| c.is_ascii_alphabetic());
    has_digit
        && has_alpha
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '=' | '~'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(input: &str) -> String {
        crate::redact_secrets(input).0
    }

    /// Each positive must lose its secret (the second string) and still read sensibly.
    #[test]
    fn positives_are_masked() {
        let corpus: &[(&str, &str)] = &[
            ("api_key = abc123", "abc123"),
            ("API_KEY=short", "short"),
            ("apikey: hunter", "hunter"),
            ("secret = \"two words here\"", "two words here"),
            ("token = 'x1'", "x1"),
            ("password = hunter2", "hunter2"),
            ("password: pw", "pw"),
            ("passwd=Qx9", "Qx9"),
            ("pwd = letmein", "letmein"),
            ("auth = abc", "abc"),
            ("credential = c-1", "c-1"),
            ("private_key = 'pk'", "pk"),
            ("access_key = AK", "AK"),
            ("client_secret = cs", "cs"),
            ("OPENAI_API_KEY=plainvalue", "plainvalue"),
            ("export STRIPE_KEY=abc", "abc"),
            ("GITHUB_TOKEN = abc", "abc"),
            ("AWS_SECRET = s3cr3t", "s3cr3t"),
            ("DB_PASSWORD=pw", "pw"),
            ("\"password\": \"hunter2\",", "hunter2"),
            ("{\"apiKey\":\"k-1\",\"model\":\"m\"}", "k-1"),
            ("  clientSecret: 'value'", "value"),
            ("- token: abc", "abc"),
            ("'password' => 'secret-word'", "secret-word"),
            ("token := \"go-value\"", "go-value"),
            ("spring.datasource.password=pw9", "pw9"),
            ("Authorization: Bearer abc", "abc"),
        ];
        for (input, secret) in corpus {
            let out = masked(input);
            assert!(out.contains(MASK), "{input:?} -> {out:?}");
            // The secret itself is gone; the name stays readable.
            assert!(!out.contains(secret), "{input:?} -> {out:?}");
        }
        // Connection strings, put together here so the repository's own secret scan never
        // sees a credentialed address in the source.
        for (scheme, user, secret, host) in [
            ("postgres", "admin", "s3cret", "db.local:5432/app"),
            ("mongodb+srv", "user", "pa55", "cluster0.example.net/db"),
            ("redis", "", "onlypass", "localhost:6379"),
        ] {
            let input = format!("DATABASE_URL={scheme}{}{user}:{secret}@{host}", "://");
            let out = masked(&input);
            assert!(!out.contains(secret), "{input:?} -> {out:?}");
            assert!(out.contains(&format!("{user}:{MASK}@{host}")), "{out:?}");
        }
    }

    #[test]
    fn the_rest_of_a_masked_line_stays_readable() {
        assert_eq!(masked("api_key = abc123"), format!("api_key = {MASK}"));
        assert_eq!(
            masked("{\"apiKey\":\"k-1\",\"model\":\"m\"}"),
            format!("{{\"apiKey\":\"{MASK}\",\"model\":\"m\"}}")
        );
        let address = ["postgres", "://admin", ":s3cret", "@db.local/app"].concat();
        assert_eq!(
            masked(&format!("url: {address}")),
            format!("url: postgres://admin:{MASK}@db.local/app")
        );
        assert_eq!(
            masked("Authorization: Bearer abc"),
            format!("Authorization: Bearer {MASK}")
        );
    }

    #[test]
    fn negatives_stay_as_they_are() {
        let corpus = [
            "The token is stored in the keychain.",
            "Use a token: it expires after an hour.",
            "Ask for the password when the person signs in.",
            "max_tokens = 4096",
            "primary_key = id",
            "public_key = ssh-ed25519 AAAA",
            "PUBLIC_KEY=abc",
            "cache_key = \"users\"",
            "password = os.environ[\"PASSWORD\"]",
            "token = get_token()",
            "api_key = ${OPENAI_API_KEY}",
            "API_KEY=$API_KEY",
            "password: \"{{ secrets.DB }}\"",
            "secret = null",
            "token: true",
            "if password == expected {",
            "See https://example.com/docs/token for details.",
            "Note: secret word",
            "password =",
            "Edited C:/Work/src/main.rs at commit 1a2b3c4d5e6f7a8b9c0d1e2f",
            "auth flow: see the docs",
            "token_count = 12 tokens",
        ];
        for input in corpus {
            let (out, count) = crate::redact_secrets(input);
            assert_eq!(out, input, "{input:?}");
            assert_eq!(count, 0, "{input:?}");
        }
    }

    #[test]
    fn a_private_key_block_is_masked_whole() {
        let begin = ["-----BEGIN RSA ", "PRIVATE KEY-----"].concat();
        let end = ["-----END RSA ", "PRIVATE KEY-----"].concat();
        let input = format!(
            "before\n{begin}\nProc-Type: 4,ENCRYPTED\nMIIEowIBAAKCAQEAx1y2z3\nABCDEFGHabcdefgh0123+/==\n{end}\nafter\n"
        );
        let (out, count) = crate::redact_secrets(&input);
        assert_eq!(count, 1, "{out}");
        assert!(!out.contains("MIIEowIBAAKCAQEAx1y2z3"), "{out}");
        assert!(!out.contains("ABCDEFGH"), "{out}");
        assert!(!out.contains("BEGIN"), "{out}");
        assert!(
            out.starts_with("before\n") && out.ends_with("after\n"),
            "{out}"
        );
        // Line numbers stay.
        assert_eq!(out.lines().count(), input.lines().count());
    }

    #[test]
    fn a_private_key_on_one_line_is_masked() {
        let begin = ["-----BEGIN OPENSSH ", "PRIVATE KEY-----"].concat();
        let end = ["-----END OPENSSH ", "PRIVATE KEY-----"].concat();
        let input = format!("{{\"key\": \"{begin}\\nb3BlbnNzaC1rZXk\\n{end}\\n\", \"n\": 1}}");
        let out = masked(&input);
        assert!(!out.contains("b3BlbnNzaC1rZXk"), "{out}");
        assert!(out.contains("\"n\": 1"), "{out}");
    }

    #[test]
    fn a_key_block_without_its_end_stops_at_prose() {
        let begin = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        let input = format!("{begin}\nMIIBVQIBADANBgkqhkiG9w0BAQEFAASC\nThat was all of it.\n");
        let out = masked(&input);
        assert!(!out.contains("MIIBVQ"), "{out}");
        assert!(out.contains("That was all of it."), "{out}");
    }

    /// Review 5 Nov 2026 (M5): the gaps the review found, each must lose its secret.
    #[test]
    fn review_gaps_are_masked() {
        let corpus: &[(&str, &str)] = &[
            // Values starting with ! @ * & < or holding a bracket.
            ("password = !Secr3t", "Secr3t"),
            ("password: @dm1n", "dm1n"),
            ("token: *starred", "starred"),
            ("api_key = <abc123", "abc123"),
            ("password = pa(ss", "pa(ss"),
            ("secret = ab[cd", "ab[cd"),
            ("password: &pw hunter2", "hunter2"),
            // Several words after a key-like name.
            ("password = correct horse battery staple", "horse battery"),
            ("passphrase: open sesame now", "sesame"),
            ("DB_PASSWORD=two words", "two words"),
            // Names the review listed.
            ("DB_PASS=letmein", "letmein"),
            ("REDIS_PASS = r3dis", "r3dis"),
            ("PGPASSWORD=pgsecret", "pgsecret"),
            ("passphrase = phr4se", "phr4se"),
            ("SECRET_KEY_BASE=abcdef0123", "abcdef0123"),
            ("_auth=dXNlcjpwYXNz", "dXNlcjpwYXNz"),
            (
                "//registry.example.org/:_authToken=npmtokenvalue",
                "npmtokenvalue",
            ),
            ("    client-key-data: LS0tLS1CRUdJTg", "LS0tLS1CRUdJTg"),
            ("    client-certificate-data: Q0VSVA", "Q0VSVA"),
            ("    token: kube-token-value", "kube-token-value"),
        ];
        for (input, secret) in corpus {
            let out = masked(input);
            assert!(out.contains(MASK), "{input:?} -> {out:?}");
            assert!(!out.contains(secret), "{input:?} -> {out:?}");
        }
    }

    #[test]
    fn yaml_block_values_are_masked_whole() {
        let input = "db:\n  password: |\n    first-line-secret\n    second-line-secret\n  host: db.local\nother: 1\n";
        let out = masked(input);
        assert!(!out.contains("first-line-secret"), "{out}");
        assert!(!out.contains("second-line-secret"), "{out}");
        assert!(
            out.contains("host: db.local") && out.contains("other: 1"),
            "{out}"
        );
        assert_eq!(out.lines().count(), input.lines().count());
        let folded = "token: >-\n  folded-secret\n\nnext: value\n";
        let out = masked(folded);
        assert!(
            !out.contains("folded-secret") && out.contains("next: value"),
            "{out}"
        );
        let vault = "password: !vault |\n  $ANSIBLE_VAULT;1.1;AES256\n  3133376263\nuser: me\n";
        let out = masked(vault);
        assert!(
            !out.contains("3133376263") && out.contains("user: me"),
            "{out}"
        );
        // A block value of an ordinary name stays.
        let plain = "description: |\n  Some words here.\n";
        assert_eq!(masked(plain), plain);
    }

    #[test]
    fn pgp_blocks_with_headers_and_putty_keys_are_masked() {
        let begin = ["-----BEGIN PGP ", "PRIVATE KEY BLOCK-----"].concat();
        let end = ["-----END PGP ", "PRIVATE KEY BLOCK-----"].concat();
        let input = format!(
            "{begin}\nVersion: GnuPG v2\nComment: made for a test\nHash: SHA256\n\nlQOYBF0aBcDeFgHiJkLmNoPq\nrStUvWxYz0123456789+/AB\n=AbCd\n{end}\nafter\n"
        );
        let out = masked(&input);
        assert!(!out.contains("lQOYBF0aBcDeFgHiJkLmNoPq"), "{out}");
        assert!(!out.contains("rStUvWxYz0123456789"), "{out}");
        assert!(out.ends_with("after\n"), "{out}");
        let ppk = "PuTTY-User-Key-File-3: ssh-ed25519\nEncryption: none\nComment: test\nPublic-Lines: 1\nAAAAC3NzaC1lZDI1NTE5AAAAIPublic\nPrivate-Lines: 2\nAAAAIPrivateBodyOne\nAAAAIPrivateBodyTwo\nPrivate-MAC: 0123456789abcdef0123\n";
        let out = masked(ppk);
        assert!(
            !out.contains("PrivateBodyOne") && !out.contains("PrivateBodyTwo"),
            "{out}"
        );
        assert!(!out.contains("0123456789abcdef0123"), "{out}");
        assert!(out.contains("AAAAC3NzaC1lZDI1NTE5AAAAIPublic"), "{out}");
        assert_eq!(out.lines().count(), ppk.lines().count());
    }

    #[test]
    fn connection_passwords_holding_a_slash_are_masked() {
        let address = ["postgres", "://admin", ":pa/ss+word", "@db.local:5432/app"].concat();
        let out = masked(&format!("url = {address}"));
        assert!(!out.contains("pa/ss"), "{out}");
        assert!(
            out.contains("admin:") && out.contains("@db.local:5432/app"),
            "{out}"
        );
        // A port and a path with an @ further on aren't a password.
        let port = ["https", "://host:8080/users/@me"].concat();
        assert_eq!(masked(&port), port);
    }

    #[test]
    fn token_shapes_the_review_listed_are_masked() {
        let long = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8";
        for prefix in ["sk_live_", "rk_live_", "pk_live_", "npm_", "hf_"] {
            let token = format!("{prefix}{long}");
            let out = masked(&format!("value {token} end"));
            assert!(!out.contains(long), "{prefix}: {out}");
        }
        let sendgrid = [
            "SG",
            ".abcdefghijklmnop0123",
            ".qrstuvwxyzABCDEF4567890abcdef",
        ]
        .concat();
        assert!(!masked(&format!("key {sendgrid}")).contains("qrstuvwxyz"));
        for prefix in ["xoxb-", "xoxp-", "xoxa-", "xoxs-", "glpat-"] {
            let token = format!("{prefix}{long}");
            assert!(!masked(&token).contains(long), "{prefix}");
        }
    }

    #[test]
    fn review_negatives_stay_as_they_are() {
        let corpus = [
            "npm_config_cache = C:/cache",
            "Run npm_install_helper to set it up.",
            "Deploy to sg.example.com today.",
            "password: \"{{ secrets.DB }}\"",
            "password = os.environ[\"PASSWORD\"]",
            "token = get_token()",
            "let secret = vec![0u8; 32];",
            "password = hash(input) + salt",
            "token = await fetch_token(client)",
            "password: <your-password-here>",
            "password: !Ref DbPassword",
            "API_KEY=$API_KEY",
            "secret = ${VAULT_SECRET}",
            "The password must be long. Use a passphrase you remember well and change it.",
            "password: Enter the password your administrator gave you when you first joined",
            "bypass = true",
            "description: |",
        ];
        for input in corpus {
            let (out, count) = crate::redact_secrets(input);
            assert_eq!(out, input, "{input:?}");
            assert_eq!(count, 0, "{input:?}");
        }
    }

    /// Review 5 Nov 2026 (M1): code in the person's own files that only names a secret. Type
    /// annotations, identifiers and environment lookups stay readable.
    #[test]
    fn code_that_names_a_secret_stays_readable() {
        let corpus = [
            // Type annotations.
            "  password: string;",
            "  token: string | null;",
            "  apiKey?: string;",
            "  secret: number[],",
            "    pub password: String,",
            "    pub token: Option<String>,",
            "fn login(user: &str, password: &str) -> bool {",
            "fn sign(key: &'a str, secret: &'a str) {}",
            "  access_token: string | undefined = undefined;",
            "def connect(host: str, password: str, port: int):",
            "  refreshToken: Promise<string>;",
            // Environment lookups.
            "  apiKey: process.env.API_KEY,",
            "const token = process.env.GITHUB_TOKEN;",
            "  apiKey: process.env[\"OPENAI_API_KEY\"],",
            "password = os.environ[\"DB_PASSWORD\"]",
            "password = os.getenv(\"DB_PASSWORD\")",
            "let token = env::var(\"TOKEN\")?;",
            "let token = std::env::var(\"GITHUB_TOKEN\").unwrap_or_default();",
            "$password = $env:DB_PASSWORD",
            "password: ${DB_PASSWORD}",
            "set PASSWORD=%DB_PASSWORD%",
            "const key = import.meta.env.VITE_API_KEY;",
            // Identifiers.
            "  token: token,",
            "  token,",
            "    apiKey: apiKey,",
            "  api_key: apiKey,",
            "f(password=password)",
            "client = Client(api_key=api_key, timeout=5)",
            "login(user=user, password=saved_password)",
            "  secret: config.secret,",
            "  password: this.password,",
            "const token = savedToken;",
            "self.password = password",
            "token = token",
            "PASSWORD=password",
        ];
        for input in corpus {
            let (out, count) = crate::redact_secrets(input);
            assert_eq!(out, input, "{input:?}");
            assert_eq!(count, 0, "{input:?}");
        }
    }

    /// The other side of M1: literal values that look like the shapes above stay masked.
    #[test]
    fn literals_beside_code_shapes_stay_masked() {
        let corpus: &[(&str, &str)] = &[
            ("password = hunter2", "hunter2"),
            ("DB_PASSWORD=letmein", "letmein"),
            ("password: hunter2", "hunter2"),
            ("token: abc123", "abc123"),
            ("  password: \"string\";", "string\";"),
            ("  apiKey: \"live-key-value\",", "live-key-value"),
            ("const token = \"tok-value\";", "tok-value"),
            ("f(password=\"hunter2\")", "hunter2"),
            (
                "Server=db;User Id=me;Password=myPassword;Timeout=3",
                "myPassword",
            ),
            ("Password=myPassword;", "myPassword"),
            ("password = hunter2 ; ini comment", "hunter2"),
            ("password: abc,def", "abc"),
            ("PASSWORD=string", "=string"),
            ("token: stringy", "stringy"),
            ("secret: Option<Secret9>", "Secret9"),
            ("api_key = process", "process"),
            ("API_KEY=abc,", "abc"),
            ("export DB_PASSWORD=hunter2)", "hunter2"),
            ("set PASSWORD=letmein;", "letmein"),
            ("password = abc.def", "abc.def"),
            ("token: process.env", "process.env"),
        ];
        for (input, secret) in corpus {
            let out = masked(input);
            assert!(out.contains(MASK), "{input:?} -> {out:?}");
            assert!(!out.contains(secret), "{input:?} -> {out:?}");
        }
    }
}
