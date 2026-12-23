use hangar_core::{EditableValue, EditableValueSet, ValueEditRequest, ValueEditResult};
use std::fs;
use std::path::Path;
use toml_edit::{Item as TomlItem, Value as TomlValue};

const MAX_VALUE_FILE_BYTES: usize = 2 * 1024 * 1024;
const MAX_EDITABLE_VALUES: usize = 200;
const MINIFIED_LINE_BYTES: usize = 512;
const MINIFIED_SYNTAX_MARKERS: usize = 16;

pub(crate) struct PreparedValueEdit {
    pub source: String,
    pub content: String,
    pub changed: EditableValue,
}

pub(crate) fn editable_values(
    state: &super::AppState,
    node_id: i64,
) -> Result<EditableValueSet, String> {
    let (path, source) = read_authorized_source(state, node_id)?;
    extract_values(node_id, &path, &source)
}

pub(crate) fn apply_value_edit(
    state: &super::AppState,
    node_id: i64,
    request: &ValueEditRequest,
) -> Result<ValueEditResult, String> {
    let prepared = prepare_value_edit(state, node_id, request)?;
    apply_prepared_value_edit(state, node_id, request, prepared)
}

pub(crate) fn apply_prepared_value_edit(
    state: &super::AppState,
    node_id: i64,
    request: &ValueEditRequest,
    prepared: PreparedValueEdit,
) -> Result<ValueEditResult, String> {
    let outcome = super::edit_snapshot::write_file_with_snapshot(
        state,
        node_id,
        &prepared.content,
        "value",
        None,
        Some(&request.expected_source_hash),
    )?;
    let mut message = "Value saved. The previous file version is available in history.".to_string();
    if let Some(warning) = outcome.ledger_warning {
        message.push(' ');
        message.push_str(&warning);
    }
    Ok(ValueEditResult {
        node_id,
        snapshot_id: outcome.snapshot_id,
        source_hash: outcome.after_hash,
        value: prepared.changed,
        message,
    })
}

pub(crate) fn prepare_value_edit(
    state: &super::AppState,
    node_id: i64,
    request: &ValueEditRequest,
) -> Result<PreparedValueEdit, String> {
    let (path, source) = read_authorized_source(state, node_id)?;
    let values = extract_values(node_id, &path, &source)?;
    let (content, changed) = apply_value_to_source(&source, &values, request)?;
    validate_content_after_edit(&path, &content)?;
    Ok(PreparedValueEdit {
        source,
        content,
        changed,
    })
}

fn read_authorized_source(
    state: &super::AppState,
    node_id: i64,
) -> Result<(String, String), String> {
    let (path, project_paths) = super::resolve_ai_explain_inventory_target(state, node_id)?;
    super::validate_ai_explain_disk_target(&path, &project_paths)?;
    let metadata = fs::metadata(&path).map_err(|error| {
        format!("Values unavailable: the file could not be inspected ({error}).")
    })?;
    if metadata.len() > MAX_VALUE_FILE_BYTES as u64 {
        return Err(
            "Values unavailable: this file is above the safe editing size limit.".to_string(),
        );
    }
    let bytes = fs::read(&path)
        .map_err(|error| format!("Values unavailable: the file could not be read ({error})."))?;
    let source = String::from_utf8(bytes)
        .map_err(|_| "Values unavailable: this file is not UTF-8 text.".to_string())?;
    Ok((path, source))
}

fn extract_values(node_id: i64, path: &str, source: &str) -> Result<EditableValueSet, String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let supported = matches!(extension.as_str(), "json" | "toml")
        || SourceLanguage::from_extension(&extension).is_some();
    if !supported {
        return Err("Values are available for JSON, TOML and supported source files.".to_string());
    }
    if looks_minified(source) {
        return Err(
            "Values unavailable: minified files are not eligible for safe literal editing."
                .to_string(),
        );
    }
    let values = match extension.as_str() {
        "json" => extract_json_values(source)?,
        "toml" => extract_toml_values(source)?,
        _ => SourceScanner::new(
            source,
            SourceLanguage::from_extension(&extension).expect("supported source extension"),
        )
        .scan()?,
    };
    if values.is_empty() {
        return Err(
            "No safely editable string, number or toggle was found in this file.".to_string(),
        );
    }
    Ok(EditableValueSet {
        node_id,
        path: path.to_string(),
        format: extension,
        source_hash: source_hash(source),
        values,
    })
}

fn apply_value_to_source(
    source: &str,
    set: &EditableValueSet,
    request: &ValueEditRequest,
) -> Result<(String, EditableValue), String> {
    if source_hash(source) != request.expected_source_hash
        || set.source_hash != request.expected_source_hash
    {
        return Err(
            "Not saved: the file changed on disk. Reload Values before trying again.".to_string(),
        );
    }
    let current = set
        .values
        .iter()
        .find(|value| value.id == request.value_id)
        .ok_or_else(|| "Not saved: that value is no longer present. Reload Values.".to_string())?;
    let start = usize::try_from(current.start_byte)
        .map_err(|_| "Not saved: invalid value position.".to_string())?;
    let end = usize::try_from(current.end_byte)
        .map_err(|_| "Not saved: invalid value position.".to_string())?;
    let raw = source
        .get(start..end)
        .ok_or_else(|| "Not saved: the value position is no longer valid.".to_string())?;
    if raw != current.raw_value || raw != request.expected_raw_value {
        return Err(
            "Not saved: this value changed on disk. Reload Values before trying again.".to_string(),
        );
    }
    let replacement = encode_value(
        &set.format,
        &current.kind,
        &request.new_value,
        &current.raw_value,
    )?;
    if replacement == raw {
        return Err("Not saved: the value is unchanged.".to_string());
    }
    let mut content = String::with_capacity(source.len() - raw.len() + replacement.len());
    content.push_str(&source[..start]);
    content.push_str(&replacement);
    content.push_str(&source[end..]);
    validate_format(&set.format, &content)?;
    let refreshed = extract_values(set.node_id, &set.path, &content)?;
    let changed = refreshed
        .values
        .iter()
        .find(|value| value.path == current.path)
        .cloned()
        .ok_or_else(|| "Not saved: the edited value could not be verified.".to_string())?;
    Ok((content, changed))
}

fn encode_value(format: &str, kind: &str, value: &str, raw: &str) -> Result<String, String> {
    match (format, kind) {
        ("json", "string") => serde_json::to_string(value)
            .map_err(|error| format!("Not saved: invalid text value ({error}).")),
        ("json", "number") => match serde_json::from_str::<serde_json::Value>(value.trim()) {
            Ok(serde_json::Value::Number(number)) => Ok(number.to_string()),
            _ => Err("Not saved: enter a valid JSON number.".to_string()),
        },
        ("json", "boolean") | ("toml", "boolean") => match value.trim() {
            "true" => Ok("true".to_string()),
            "false" => Ok("false".to_string()),
            _ => Err("Not saved: a toggle must be true or false.".to_string()),
        },
        ("toml", "string") => Ok(TomlValue::from(value.to_string()).to_string()),
        ("toml", "number") => {
            let trimmed = value.trim();
            if let Ok(integer) = trimmed.parse::<i64>() {
                return Ok(TomlValue::from(integer).to_string());
            }
            let float = trimmed
                .parse::<f64>()
                .map_err(|_| "Not saved: enter a valid TOML number.".to_string())?;
            if !float.is_finite() {
                return Err("Not saved: enter a finite TOML number.".to_string());
            }
            Ok(TomlValue::from(float).to_string())
        }
        (_, "string") if SourceLanguage::from_extension(format).is_some() => encode_source_string(
            raw,
            value,
            SourceLanguage::from_extension(format).expect("supported source extension"),
        ),
        (_, "number") if SourceLanguage::from_extension(format).is_some() => {
            let trimmed = value.trim();
            if safe_source_number(trimmed) {
                Ok(trimmed.to_string())
            } else {
                Err("Not saved: enter a plain decimal or hexadecimal number.".to_string())
            }
        }
        (_, "boolean") if SourceLanguage::from_extension(format).is_some() => {
            let enabled = match value.trim().to_ascii_lowercase().as_str() {
                "true" => true,
                "false" => false,
                _ => return Err("Not saved: a toggle must be true or false.".to_string()),
            };
            if matches!(format, "py" | "pyw") {
                Ok(if enabled { "True" } else { "False" }.to_string())
            } else {
                Ok(if enabled { "true" } else { "false" }.to_string())
            }
        }
        (_, "color") if SourceLanguage::from_extension(format).is_some() => {
            let trimmed = value.trim();
            if safe_hex_color(trimmed) {
                Ok(trimmed.to_string())
            } else {
                Err("Not saved: enter a hex colour such as #0f8 or #00ff88.".to_string())
            }
        }
        _ => Err("Not saved: this value type is not supported.".to_string()),
    }
}

fn validate_format(format: &str, source: &str) -> Result<(), String> {
    if looks_minified(source) {
        return Err(
            "Not saved: minified files are not eligible for safe literal editing.".to_string(),
        );
    }
    match format {
        "json" => serde_json::from_str::<serde_json::Value>(source)
            .map(|_| ())
            .map_err(|error| format!("Not saved: the result would not be valid JSON ({error}).")),
        "toml" => toml_edit::ImDocument::parse(source)
            .map(|_| ())
            .map_err(|error| format!("Not saved: the result would not be valid TOML ({error}).")),
        _ if SourceLanguage::from_extension(format).is_some() => SourceScanner::new(
            source,
            SourceLanguage::from_extension(format).expect("supported source extension"),
        )
        .validate()
        .map_err(|error| format!("Not saved: the source lexical boundary check failed ({error}).")),
        _ => Err("Not saved: unsupported value format.".to_string()),
    }
}

pub(crate) fn validate_content_after_edit(path: &str, source: &str) -> Result<(), String> {
    let extension = Path::new(path)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "json" | "toml" => validate_format(&extension, source),
        _ if SourceLanguage::from_extension(&extension).is_some() => {
            validate_format(&extension, source)
        }
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceLanguage {
    JavaScript,
    Python,
    Rust,
    Go,
    CFamily,
    Cpp,
    Java,
    CSharp,
    Kotlin,
    Css,
    Scss,
}

impl SourceLanguage {
    fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" => Some(Self::JavaScript),
            "py" | "pyw" => Some(Self::Python),
            "rs" => Some(Self::Rust),
            "go" => Some(Self::Go),
            "c" | "h" => Some(Self::CFamily),
            "cc" | "cpp" | "cxx" | "hpp" => Some(Self::Cpp),
            "java" => Some(Self::Java),
            "cs" => Some(Self::CSharp),
            "kt" | "kts" => Some(Self::Kotlin),
            "css" => Some(Self::Css),
            "scss" => Some(Self::Scss),
            _ => None,
        }
    }

    fn hash_comments(self) -> bool {
        self == Self::Python
    }

    fn slash_comments(self) -> bool {
        self != Self::Python
    }

    fn editable_single_quotes(self) -> bool {
        matches!(
            self,
            Self::JavaScript | Self::Python | Self::Css | Self::Scss
        )
    }

    fn editable_backticks(self) -> bool {
        self == Self::JavaScript
    }

    fn css(self) -> bool {
        matches!(self, Self::Css | Self::Scss)
    }
}

struct SourceScanner<'a> {
    source: &'a str,
    bytes: &'a [u8],
    cursor: usize,
    language: SourceLanguage,
    values: Vec<EditableValue>,
    extracting: bool,
    extraction_issue: bool,
    previous_token: Option<&'a str>,
    last_token: Option<&'a str>,
}

impl<'a> SourceScanner<'a> {
    fn new(source: &'a str, language: SourceLanguage) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            cursor: 0,
            language,
            values: Vec::new(),
            extracting: true,
            extraction_issue: false,
            previous_token: None,
            last_token: None,
        }
    }

    fn validate(mut self) -> Result<(), String> {
        // Eligibility for individual Values is not a whole-file write gate.
        // Keep the existing complete lexical pass for manual source edits.
        self.extracting = false;
        self.scan().map(|_| ())
    }

    fn scan(mut self) -> Result<Vec<EditableValue>, String> {
        while self.cursor < self.bytes.len() {
            if self.language.hash_comments() && self.bytes[self.cursor] == b'#' {
                self.skip_line_comment();
                continue;
            }
            if self.language.slash_comments()
                && self.bytes.get(self.cursor..self.cursor + 2) == Some(b"//")
            {
                self.skip_line_comment();
                continue;
            }
            if self.language.slash_comments()
                && self.bytes.get(self.cursor..self.cursor + 2) == Some(b"/*")
            {
                self.skip_block_comment()?;
                continue;
            }
            let start = self.cursor;
            let byte = self.bytes[self.cursor];
            if self.language == SourceLanguage::Rust
                && byte == b'\''
                && self.rust_lifetime_at_cursor()
            {
                self.cursor += 1;
                self.scan_identifier();
                continue;
            }
            if matches!(byte, b'\'' | b'"' | b'`') {
                self.scan_string(byte)?;
                self.remember_javascript_token(start);
                continue;
            }
            if self.language.css() && byte == b'#' && self.scan_hex_color() {
                continue;
            }
            if is_ident_start(byte) {
                self.scan_identifier();
                self.remember_javascript_token(start);
                continue;
            }
            if (byte.is_ascii_digit()
                || (byte == b'-'
                    && self
                        .bytes
                        .get(self.cursor + 1)
                        .is_some_and(u8::is_ascii_digit)))
                && self.scan_number()
            {
                self.remember_javascript_token(start);
                continue;
            }
            self.advance_char();
            self.remember_javascript_token(start);
        }
        if self.extraction_issue {
            Err("Values unavailable: this file has interpolated expression boundaries that cannot be mapped safely to individual values. Whole-file text editing retains its normal review and validation.".to_string())
        } else {
            Ok(self.values)
        }
    }

    fn remember_javascript_token(&mut self, start: usize) {
        if !self.extracting || self.language != SourceLanguage::JavaScript {
            return;
        }
        let token = &self.source[start..self.cursor];
        if token
            .chars()
            .all(|ch| ch.is_whitespace() || ch == '\u{feff}')
        {
            return;
        }
        // Comment branches never call this method. Use the tokens already
        // traversed by the scanner, not a reverse guess through comment text.
        self.previous_token = self.last_token;
        self.last_token = Some(token);
    }

    fn skip_line_comment(&mut self) {
        while self.cursor < self.bytes.len() && !matches!(self.bytes[self.cursor], b'\r' | b'\n') {
            self.advance_char();
        }
    }

    fn skip_block_comment(&mut self) -> Result<(), String> {
        self.cursor += 2;
        while self.cursor + 1 < self.bytes.len() {
            if self.bytes.get(self.cursor..self.cursor + 2) == Some(b"*/") {
                self.cursor += 2;
                return Ok(());
            }
            self.advance_char();
        }
        Err("an existing block comment is not terminated".to_string())
    }

    fn scan_string(&mut self, quote: u8) -> Result<(), String> {
        let start = self.cursor;
        if self.extracting
            && quote == b'"'
            && matches!(self.language, SourceLanguage::CFamily | SourceLanguage::Cpp)
        {
            let prefix = self.source[..start]
                .rsplit(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                .next()
                .unwrap_or_default();
            if matches!(prefix, "R" | "u8R" | "uR" | "UR" | "LR") {
                return self.skip_cpp_raw_string();
            }
        }
        if self.extracting && quote == b'"' && self.language == SourceLanguage::CSharp {
            let prefix = &self.source[..start];
            if prefix.ends_with('$') || prefix.ends_with("$@") {
                self.extraction_issue = true;
            }
            if prefix.ends_with('@') && !self.extraction_issue {
                return self.skip_csharp_verbatim_string();
            }
        }
        if self.extracting
            && !self.extraction_issue
            && quote == b'"'
            && matches!(
                self.language,
                SourceLanguage::Kotlin | SourceLanguage::Java | SourceLanguage::CSharp
            )
            && self.bytes.get(start..start + 3) == Some(b"\"\"\"")
        {
            return self.skip_opaque_triple_string();
        }
        // Go raw strings have no escapes: a trailing backslash cannot consume
        // their closing backtick. They remain outside the editable scalar set.
        if self.language == SourceLanguage::Go && quote == b'`' {
            self.cursor += 1;
            while self.cursor < self.bytes.len() {
                let byte = self.bytes[self.cursor];
                self.advance_char();
                if byte == b'`' {
                    return Ok(());
                }
            }
            return Err("an existing raw string is not terminated".to_string());
        }
        if self.language == SourceLanguage::Rust && quote == b'"' {
            if let Some(hashes) = self.rust_raw_string_hashes(start) {
                return self.skip_rust_raw_string(hashes);
            }
        }
        if self.language == SourceLanguage::Python
            && self.bytes.get(start..start + 3) == Some(&[quote, quote, quote])
        {
            self.cursor += 3;
            while self.cursor + 2 < self.bytes.len() {
                if self.bytes.get(self.cursor..self.cursor + 3) == Some(&[quote, quote, quote]) {
                    self.cursor += 3;
                    return Ok(());
                }
                if self.bytes[self.cursor] == b'\\' {
                    self.skip_escaped_character();
                } else {
                    self.advance_char();
                }
            }
            return Err("an existing triple-quoted string is not terminated".to_string());
        }
        self.cursor += 1;
        let mut has_template_expression = false;
        while self.cursor < self.bytes.len() {
            let byte = self.bytes[self.cursor];
            if byte == b'\\' {
                self.skip_escaped_character();
                continue;
            }
            if self.extracting
                && self.language == SourceLanguage::Kotlin
                && byte == b'$'
                && self.bytes.get(self.cursor + 1) == Some(&b'{')
            {
                self.extraction_issue = true;
            }
            if self.language == SourceLanguage::JavaScript
                && quote == b'`'
                && byte == b'$'
                && self.bytes.get(self.cursor + 1) == Some(&b'{')
            {
                has_template_expression = true;
                if self.extracting {
                    self.extraction_issue = true;
                }
            }
            self.advance_char();
            if byte == quote {
                let end = self.cursor;
                let special_prefix = match self.language {
                    SourceLanguage::Python | SourceLanguage::Rust => {
                        start > 0 && self.bytes[start - 1].is_ascii_alphabetic()
                    }
                    SourceLanguage::CFamily
                    | SourceLanguage::Cpp
                    | SourceLanguage::Java
                    | SourceLanguage::CSharp => {
                        start > 0
                            && (self.bytes[start - 1].is_ascii_alphabetic()
                                || matches!(self.bytes[start - 1], b'@' | b'$'))
                    }
                    SourceLanguage::JavaScript if quote == b'`' => {
                        javascript_template_has_tag(self.previous_token, self.last_token)
                    }
                    _ => false,
                };
                let editable = !special_prefix
                    && (quote == b'"'
                        || (quote == b'\'' && self.language.editable_single_quotes())
                        || (quote == b'`'
                            && self.language.editable_backticks()
                            && !has_template_expression));
                if self.extracting
                    && !self.extraction_issue
                    && editable
                    && self.user_facing_string(start, end)
                {
                    let raw = &self.source[start..end];
                    if let Some(display) = decode_source_string(raw, self.language) {
                        self.push("string", display, start, end);
                    }
                }
                return Ok(());
            }
        }
        Err("an existing string is not terminated".to_string())
    }

    fn skip_cpp_raw_string(&mut self) -> Result<(), String> {
        let delimiter_start = self.cursor + 1;
        let mut opening = delimiter_start;
        while self.bytes.get(opening) != Some(&b'(') {
            let Some(byte) = self.bytes.get(opening) else {
                return Err("an existing C++ raw string delimiter is not terminated".to_string());
            };
            if opening - delimiter_start >= 16
                || !byte.is_ascii_graphic()
                || matches!(byte, b'\\' | b')')
            {
                return Err(
                    "Values unavailable: the C++ raw string delimiter is unsupported.".to_string(),
                );
            }
            opening += 1;
        }
        let closing = format!("){}\"", &self.source[delimiter_start..opening]);
        let body_start = opening + 1;
        let Some(offset) = self.source[body_start..].find(&closing) else {
            return Err("an existing C++ raw string is not terminated".to_string());
        };
        self.cursor = body_start + offset + closing.len();
        Ok(())
    }

    fn skip_csharp_verbatim_string(&mut self) -> Result<(), String> {
        self.cursor += 1;
        while self.cursor < self.bytes.len() {
            let byte = self.bytes[self.cursor];
            self.advance_char();
            if byte == b'"' {
                if self.bytes.get(self.cursor) == Some(&b'"') {
                    self.cursor += 1;
                } else {
                    return Ok(());
                }
            }
        }
        Err("an existing C# verbatim string is not terminated".to_string())
    }

    fn skip_opaque_triple_string(&mut self) -> Result<(), String> {
        let width = if self.language == SourceLanguage::CSharp {
            self.bytes[self.cursor..]
                .iter()
                .take_while(|byte| **byte == b'"')
                .count()
        } else {
            3
        };
        self.cursor += width;
        while self.cursor < self.bytes.len() {
            if self
                .bytes
                .get(self.cursor..self.cursor + width)
                .is_some_and(|bytes| bytes.iter().all(|byte| *byte == b'"'))
            {
                self.cursor += width;
                return Ok(());
            }
            if self.language == SourceLanguage::Kotlin
                && self.bytes.get(self.cursor..self.cursor + 2) == Some(b"${")
            {
                self.extraction_issue = true;
            }
            if self.language == SourceLanguage::Java && self.bytes[self.cursor] == b'\\' {
                self.skip_escaped_character();
            } else {
                self.advance_char();
            }
        }
        Err("an existing multiline string is not terminated".to_string())
    }

    fn skip_escaped_character(&mut self) {
        self.cursor += 1; // The backslash itself is ASCII.
        if self.cursor < self.bytes.len() {
            let cr = self.bytes[self.cursor] == b'\r';
            self.advance_char();
            if cr && self.bytes.get(self.cursor) == Some(&b'\n') {
                self.cursor += 1;
            }
        }
    }

    fn rust_lifetime_at_cursor(&self) -> bool {
        let Some(next) = self.bytes.get(self.cursor + 1).copied() else {
            return false;
        };
        if !is_ident_start(next) {
            return false;
        }
        let mut end = self.cursor + 2;
        while self
            .bytes
            .get(end)
            .is_some_and(|byte| is_ident_continue(*byte))
        {
            end += 1;
        }
        self.bytes.get(end) != Some(&b'\'')
    }

    fn rust_raw_string_hashes(&self, quote_start: usize) -> Option<usize> {
        let mut prefix = quote_start;
        while prefix > 0 && self.bytes[prefix - 1] == b'#' {
            prefix -= 1;
        }
        if prefix > 0 && self.bytes[prefix - 1] == b'r' {
            Some(quote_start - prefix)
        } else {
            None
        }
    }

    fn skip_rust_raw_string(&mut self, hashes: usize) -> Result<(), String> {
        self.cursor += 1;
        while self.cursor < self.bytes.len() {
            if self.bytes[self.cursor] == b'"' {
                let hash_end = self.cursor + 1 + hashes;
                if hash_end <= self.bytes.len()
                    && self.bytes[self.cursor + 1..hash_end]
                        .iter()
                        .all(|byte| *byte == b'#')
                {
                    self.cursor = hash_end;
                    return Ok(());
                }
            }
            self.advance_char();
        }
        Err("an existing raw string is not terminated".to_string())
    }

    fn user_facing_string(&self, start: usize, end: usize) -> bool {
        if end <= start + 2 {
            return false;
        }
        let line_start = source_line_start(self.source, start);
        let prefix = self.source[line_start..start]
            .trim_start_matches('\u{feff}')
            .trim()
            .to_ascii_lowercase();
        !prefix.starts_with("import ")
            && !prefix.starts_with("from ")
            && !prefix.starts_with("use ")
            && !prefix.starts_with("mod ")
            && !prefix.contains("require(")
            && !prefix.contains("include(")
            && !prefix.ends_with("url(")
    }

    fn scan_identifier(&mut self) {
        let start = self.cursor;
        self.cursor += 1;
        while self
            .bytes
            .get(self.cursor)
            .is_some_and(|byte| is_ident_continue(*byte))
        {
            self.cursor += 1;
        }
        let word = &self.source[start..self.cursor];
        let is_boolean = if self.language == SourceLanguage::Python {
            matches!(word, "True" | "False")
        } else {
            matches!(word, "true" | "false")
        };
        if is_boolean {
            self.push(
                "boolean",
                word.eq_ignore_ascii_case("true").to_string(),
                start,
                self.cursor,
            );
        }
    }

    fn scan_number(&mut self) -> bool {
        let start = self.cursor;
        if start > 0 && is_ident_continue(self.bytes[start - 1]) {
            self.cursor += 1;
            return true;
        }
        if self.bytes[self.cursor] == b'-' {
            self.cursor += 1;
        }
        if self.bytes.get(self.cursor..self.cursor + 2) == Some(b"0x")
            || self.bytes.get(self.cursor..self.cursor + 2) == Some(b"0X")
        {
            self.cursor += 2;
            while self
                .bytes
                .get(self.cursor)
                .is_some_and(|byte| byte.is_ascii_hexdigit() || *byte == b'_')
            {
                self.cursor += 1;
            }
        } else {
            while self
                .bytes
                .get(self.cursor)
                .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'_')
            {
                self.cursor += 1;
            }
            if self.bytes.get(self.cursor) == Some(&b'.')
                && self
                    .bytes
                    .get(self.cursor + 1)
                    .is_some_and(u8::is_ascii_digit)
            {
                self.cursor += 1;
                while self
                    .bytes
                    .get(self.cursor)
                    .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'_')
                {
                    self.cursor += 1;
                }
            }
            if matches!(self.bytes.get(self.cursor), Some(b'e' | b'E')) {
                let exponent = self.cursor;
                self.cursor += 1;
                if matches!(self.bytes.get(self.cursor), Some(b'+' | b'-')) {
                    self.cursor += 1;
                }
                let digits = self.cursor;
                while self
                    .bytes
                    .get(self.cursor)
                    .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'_')
                {
                    self.cursor += 1;
                }
                if self.cursor == digits {
                    self.cursor = exponent;
                }
            }
        }
        let raw = &self.source[start..self.cursor];
        if safe_source_number(raw)
            && !self
                .bytes
                .get(self.cursor)
                .is_some_and(|byte| is_ident_continue(*byte))
        {
            self.push("number", raw.to_string(), start, self.cursor);
        }
        true
    }

    fn scan_hex_color(&mut self) -> bool {
        let start = self.cursor;
        let mut end = start + 1;
        while self
            .bytes
            .get(end)
            .is_some_and(|byte| byte.is_ascii_hexdigit())
            && end - start <= 8
        {
            end += 1;
        }
        let raw = &self.source[start..end];
        if safe_hex_color(raw)
            && self.css_colour_context(start)
            && !self
                .bytes
                .get(end)
                .is_some_and(|byte| byte.is_ascii_hexdigit())
        {
            self.cursor = end;
            self.push("color", raw.to_string(), start, end);
            true
        } else {
            false
        }
    }

    fn css_colour_context(&self, start: usize) -> bool {
        let line_start = source_line_start(self.source, start);
        let prefix = &self.source[line_start..start];
        let last_colon = prefix.rfind(':');
        let last_open_brace = prefix.rfind('{');
        last_colon.is_some_and(|colon| last_open_brace.is_none_or(|brace| colon > brace))
    }

    fn push(&mut self, kind: &str, display: String, start: usize, end: usize) {
        if !self.extracting || self.extraction_issue || self.values.len() >= MAX_EDITABLE_VALUES {
            return;
        }
        let (line, column) = source_position(self.source, start);
        let label = match kind {
            "string" => format!("Text on line {line}"),
            "number" => format!("Number on line {line}"),
            "boolean" => format!("Toggle on line {line}"),
            "color" => format!("Colour on line {line}"),
            _ => format!("Value on line {line}"),
        };
        self.values.push(EditableValue {
            id: format!("source:{start}:{end}"),
            path: format!("Line {line}, column {column}"),
            label,
            kind: kind.to_string(),
            display_value: display,
            raw_value: self.source[start..end].to_string(),
            start_byte: start as u64,
            end_byte: end as u64,
        });
    }

    fn advance_char(&mut self) {
        let width = self.source[self.cursor..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        self.cursor = (self.cursor + width).min(self.bytes.len());
    }
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || matches!(byte, b'_' | b'$')
}

fn is_ident_continue(byte: u8) -> bool {
    is_ident_start(byte) || byte.is_ascii_digit()
}

fn source_position(source: &str, byte_index: usize) -> (usize, usize) {
    let before = &source[..byte_index];
    let mut line = 1;
    let mut chars = before.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            line += 1;
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
        } else if ch == '\n' {
            line += 1;
        }
    }
    let column = source[source_line_start(source, byte_index)..byte_index]
        .chars()
        .count()
        + 1;
    (line, column)
}

fn source_line_start(source: &str, byte_index: usize) -> usize {
    source[..byte_index]
        .rfind(['\r', '\n'])
        .map_or(0, |index| index + 1)
}

fn javascript_template_has_tag(previous: Option<&str>, last: Option<&str>) -> bool {
    let Some(token) = last else {
        return false;
    };
    // These tokens introduce an expression, not a tag. A member such as
    // object.return is still a tag even though its property name is a keyword.
    if matches!(
        token,
        "return" | "throw" | "void" | "typeof" | "delete" | "case" | "in" | "instanceof"
    ) && previous != Some(".")
    {
        return false;
    }
    // await/yield/of can also name actual tags in script contexts. Without a
    // scope grammar, omit those templates rather than guess their cooked value.
    token.chars().next_back().is_some_and(|ch| {
        // Unknown non-ASCII characters may continue a JS identifier (including
        // combining marks/ZWNJ/ZWJ). Never guess that they delimit a plain template.
        !ch.is_ascii()
            || ch.is_ascii_alphanumeric()
            || matches!(ch, '_' | '$' | ')' | ']' | '\'' | '"' | '`')
    })
}

type LiteralChars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

fn literal_hex(chars: &mut LiteralChars<'_>, count: usize) -> Option<u32> {
    let mut value = 0;
    for _ in 0..count {
        value = value * 16 + chars.next()?.to_digit(16)?;
    }
    Some(value)
}

fn literal_braced_hex(chars: &mut LiteralChars<'_>, underscores: bool) -> Option<u32> {
    if chars.next()? != '{' {
        return None;
    }
    let mut value = 0;
    let mut digits = 0;
    loop {
        match chars.next()? {
            '}' if digits > 0 => return Some(value),
            '_' if underscores && digits > 0 => {}
            ch if digits < 6 => {
                value = value * 16 + ch.to_digit(16)?;
                digits += 1;
            }
            _ => return None,
        }
    }
}

fn javascript_unicode(chars: &mut LiteralChars<'_>) -> Option<char> {
    if chars.peek() == Some(&'{') {
        return char::from_u32(literal_braced_hex(chars, false)?);
    }
    let first = literal_hex(chars, 4)?;
    let codepoint = if (0xd800..=0xdbff).contains(&first) {
        if chars.next()? != '\\' || chars.next()? != 'u' {
            return None;
        }
        let second = literal_hex(chars, 4)?;
        if !(0xdc00..=0xdfff).contains(&second) {
            return None;
        }
        0x10000 + ((first - 0xd800) << 10) + second - 0xdc00
    } else {
        first
    };
    char::from_u32(codepoint)
}

/// Values shows decoded text, never a guessed escape spelling. Unsupported
/// byte strings, lone surrogates, interpolation and dialect-specific escapes
/// omit this scalar only; the surrounding file still receives its normal check.
fn decode_source_string(raw: &str, language: SourceLanguage) -> Option<String> {
    let quote = raw.chars().next()?;
    if raw.len() < 2 || !matches!(quote, '\'' | '"' | '`') || !raw.ends_with(quote) {
        return None;
    }
    let mut output = String::new();
    let mut chars = raw[1..raw.len() - 1].chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            if (language == SourceLanguage::Kotlin
                && ch == '$'
                && chars
                    .peek()
                    .is_some_and(|ch| ch.is_alphabetic() || matches!(ch, '_' | '{' | '`')))
                || (language == SourceLanguage::Scss && ch == '#' && chars.peek() == Some(&'{'))
            {
                return None;
            }
            if language.css() && ch == '\u{c}' {
                return None;
            }
            if matches!(ch, '\r' | '\n') {
                if (language != SourceLanguage::JavaScript || quote != '`')
                    && language != SourceLanguage::Rust
                {
                    return None;
                }
                if ch == '\r' {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    } else if language == SourceLanguage::Rust {
                        return None;
                    }
                }
                output.push('\n');
                continue;
            }
            output.push(ch);
            continue;
        }
        let escaped = chars.next()?;
        if matches!(escaped, '\r' | '\n') || (language.css() && escaped == '\u{c}') {
            let paired_lf = escaped == '\r' && chars.peek() == Some(&'\n');
            if paired_lf {
                chars.next();
            }
            match language {
                SourceLanguage::JavaScript
                | SourceLanguage::Python
                | SourceLanguage::Css
                | SourceLanguage::Scss => {}
                SourceLanguage::Rust if escaped == '\n' || paired_lf => {
                    while chars
                        .peek()
                        .is_some_and(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n'))
                    {
                        chars.next();
                    }
                }
                _ => return None,
            }
            continue;
        }
        // CSS escapes are 1-6 hex digits plus one optional whitespace unit,
        // or the next character literally. In CSS, \n means n, not newline.
        if language.css() {
            if let Some(mut value) = escaped.to_digit(16) {
                for _ in 1..6 {
                    let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(16)) else {
                        break;
                    };
                    chars.next();
                    value = value * 16 + digit;
                }
                if chars
                    .peek()
                    .is_some_and(|ch| matches!(ch, ' ' | '\t' | '\r' | '\n' | '\u{c}'))
                    && chars.next() == Some('\r')
                    && chars.peek() == Some(&'\n')
                {
                    chars.next();
                }
                // CSS substitutes U+FFFD for invalid code points. Leave these
                // malformed spellings read-only rather than normalize them.
                if value == 0 {
                    return None;
                }
                output.push(char::from_u32(value)?);
            } else {
                output.push(escaped);
            }
            continue;
        }
        let decoded = match escaped {
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            '\\' => '\\',
            '"' => '"',
            '\'' if language != SourceLanguage::Go => '\'',
            'b' if language != SourceLanguage::Rust => '\u{8}',
            'f' if !matches!(language, SourceLanguage::Rust | SourceLanguage::Kotlin) => '\u{c}',
            '$' if language == SourceLanguage::Kotlin => '$',
            'a' if matches!(language, SourceLanguage::Python | SourceLanguage::Go) => '\u{7}',
            'v' if matches!(
                language,
                SourceLanguage::JavaScript | SourceLanguage::Python | SourceLanguage::Go
            ) =>
            {
                '\u{b}'
            }
            '0' if matches!(language, SourceLanguage::JavaScript | SourceLanguage::Rust)
                && !chars.peek().is_some_and(char::is_ascii_digit) =>
            {
                '\0'
            }
            'u' => match language {
                SourceLanguage::JavaScript => javascript_unicode(&mut chars)?,
                SourceLanguage::Python | SourceLanguage::Go => {
                    char::from_u32(literal_hex(&mut chars, 4)?)?
                }
                SourceLanguage::Rust => char::from_u32(literal_braced_hex(&mut chars, true)?)?,
                // C-family Unicode escapes differ (Java preprocesses them even
                // before tokenization). Do not pretend this is a compiler.
                _ => return None,
            },
            'U' if matches!(language, SourceLanguage::Python | SourceLanguage::Go) => {
                char::from_u32(literal_hex(&mut chars, 8)?)?
            }
            'x' if matches!(
                language,
                SourceLanguage::JavaScript
                    | SourceLanguage::Python
                    | SourceLanguage::Rust
                    | SourceLanguage::Go
            ) =>
            {
                let value = literal_hex(&mut chars, 2)?;
                if matches!(language, SourceLanguage::Rust | SourceLanguage::Go) && value > 0x7f {
                    return None;
                }
                char::from_u32(value)?
            }
            '\u{2028}' | '\u{2029}' if language == SourceLanguage::JavaScript => continue,
            // JavaScript identity escapes are valid; decimal/octal spellings
            // are deliberately omitted because strict and sloppy modes differ.
            other if language == SourceLanguage::JavaScript && !other.is_ascii_digit() => other,
            _ => return None,
        };
        output.push(decoded);
    }
    if language == SourceLanguage::Scss && output.contains("#{") {
        return None;
    }
    Some(output)
}

fn encode_source_string(
    raw: &str,
    value: &str,
    language: SourceLanguage,
) -> Result<String, String> {
    let unsupported = || {
        "Not saved: this text cannot be represented faithfully by the supported literal format."
            .to_string()
    };
    if decode_source_string(raw, language).is_none()
        || (language == SourceLanguage::Scss && value.contains("#{"))
    {
        return Err(unsupported());
    }
    let quote = raw.as_bytes()[0];
    let mut encoded = String::with_capacity(value.len() + 2);
    encoded.push(quote as char);
    for ch in value.chars() {
        if language.css() && ch.is_control() {
            if ch == '\0' {
                return Err(unsupported());
            }
            encoded.push_str(&format!("\\{:x} ", ch as u32));
            continue;
        }
        match ch {
            '\\' => encoded.push_str("\\\\"),
            '\n' => encoded.push_str("\\n"),
            '\r' => encoded.push_str("\\r"),
            '\t' => encoded.push_str("\\t"),
            '\u{8}' if language != SourceLanguage::Rust => encoded.push_str("\\b"),
            '\u{c}' if !matches!(language, SourceLanguage::Rust | SourceLanguage::Kotlin) => {
                encoded.push_str("\\f")
            }
            '\u{7}' if matches!(language, SourceLanguage::Python | SourceLanguage::Go) => {
                encoded.push_str("\\a")
            }
            '\u{b}'
                if matches!(
                    language,
                    SourceLanguage::JavaScript | SourceLanguage::Python | SourceLanguage::Go
                ) =>
            {
                encoded.push_str("\\v")
            }
            '\0' if language == SourceLanguage::JavaScript => encoded.push_str("\\x00"),
            '\0' if language == SourceLanguage::Rust => encoded.push_str("\\0"),
            ch if ch as u32 == u32::from(quote) => {
                encoded.push('\\');
                encoded.push(ch);
            }
            '$' if (language == SourceLanguage::JavaScript && quote == b'`')
                || language == SourceLanguage::Kotlin =>
            {
                encoded.push_str("\\$")
            }
            ch if ch.is_control() => return Err(unsupported()),
            _ => encoded.push(ch),
        }
    }
    encoded.push(quote as char);
    if decode_source_string(&encoded, language).as_deref() != Some(value) {
        return Err(unsupported());
    }
    Ok(encoded)
}

fn safe_source_number(value: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    if value.is_empty() {
        return false;
    }
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        return separated_digits(hex, u8::is_ascii_hexdigit);
    }

    let (mantissa, exponent) = value.find(['e', 'E']).map_or((value, None), |index| {
        (&value[..index], Some(&value[index + 1..]))
    });
    if let Some(exponent) = exponent {
        let exponent = exponent
            .strip_prefix('+')
            .or_else(|| exponent.strip_prefix('-'))
            .unwrap_or(exponent);
        if !separated_digits(exponent, u8::is_ascii_digit) {
            return false;
        }
    }

    let (integer, fraction) = mantissa
        .split_once('.')
        .map_or((mantissa, None), |(integer, fraction)| {
            (integer, Some(fraction))
        });
    separated_digits(integer, u8::is_ascii_digit)
        && fraction.is_none_or(|fraction| separated_digits(fraction, u8::is_ascii_digit))
}

fn separated_digits(value: &str, is_digit: fn(&u8) -> bool) -> bool {
    let mut previous_was_digit = false;
    let mut saw_digit = false;
    for byte in value.as_bytes() {
        if is_digit(byte) {
            previous_was_digit = true;
            saw_digit = true;
        } else if *byte == b'_' && previous_was_digit {
            previous_was_digit = false;
        } else {
            return false;
        }
    }
    saw_digit && previous_was_digit
}

fn looks_minified(source: &str) -> bool {
    source.lines().any(|line| {
        if line.len() < MINIFIED_LINE_BYTES {
            return false;
        }
        let whitespace = line
            .bytes()
            .filter(|byte| byte.is_ascii_whitespace())
            .count();
        let syntax_markers = line
            .bytes()
            .filter(|byte| {
                matches!(
                    byte,
                    b'{' | b'}' | b'[' | b']' | b'(' | b')' | b',' | b':' | b';' | b'='
                )
            })
            .count();
        whitespace * 8 <= line.len() && syntax_markers >= MINIFIED_SYNTAX_MARKERS
    })
}

fn safe_hex_color(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn source_hash(source: &str) -> String {
    blake3::hash(source.as_bytes()).to_hex().to_string()
}

struct JsonScanner<'a> {
    source: &'a str,
    bytes: &'a [u8],
    cursor: usize,
    values: Vec<EditableValue>,
}

impl<'a> JsonScanner<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            cursor: 0,
            values: Vec::new(),
        }
    }

    fn scan(mut self) -> Result<Vec<EditableValue>, String> {
        self.skip_ws();
        self.value("$", "Root")?;
        Ok(self.values)
    }

    fn value(&mut self, path: &str, label: &str) -> Result<(), String> {
        self.skip_ws();
        let start = self.cursor;
        match self.bytes.get(self.cursor).copied() {
            Some(b'{') => self.object(path),
            Some(b'[') => self.array(path),
            Some(b'"') => {
                let end = self.string_end()?;
                let raw = &self.source[start..end];
                let display = serde_json::from_str::<String>(raw).map_err(|error| {
                    format!("Values unavailable: invalid JSON string ({error}).")
                })?;
                self.push(path, label, "string", display, start, end);
                Ok(())
            }
            Some(b't') | Some(b'f') => {
                while matches!(self.bytes.get(self.cursor), Some(b'a'..=b'z')) {
                    self.cursor += 1;
                }
                let raw = &self.source[start..self.cursor];
                self.push(path, label, "boolean", raw.to_string(), start, self.cursor);
                Ok(())
            }
            Some(b'n') => {
                self.cursor = (self.cursor + 4).min(self.bytes.len());
                Ok(())
            }
            Some(b'-' | b'0'..=b'9') => {
                while matches!(
                    self.bytes.get(self.cursor),
                    Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                ) {
                    self.cursor += 1;
                }
                let raw = &self.source[start..self.cursor];
                self.push(path, label, "number", raw.to_string(), start, self.cursor);
                Ok(())
            }
            _ => Err("Values unavailable: JSON positions could not be reconstructed.".to_string()),
        }
    }

    fn object(&mut self, path: &str) -> Result<(), String> {
        self.cursor += 1;
        self.skip_ws();
        if self.take(b'}') {
            return Ok(());
        }
        loop {
            self.skip_ws();
            let key_start = self.cursor;
            let key_end = self.string_end()?;
            let key = serde_json::from_str::<String>(&self.source[key_start..key_end])
                .map_err(|error| format!("Values unavailable: invalid JSON key ({error})."))?;
            self.skip_ws();
            if !self.take(b':') {
                return Err("Values unavailable: JSON key has no value.".to_string());
            }
            let child = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
            self.value(&child, &key)?;
            self.skip_ws();
            if self.take(b'}') {
                break;
            }
            if !self.take(b',') {
                return Err("Values unavailable: JSON object positions are invalid.".to_string());
            }
        }
        Ok(())
    }

    fn array(&mut self, path: &str) -> Result<(), String> {
        self.cursor += 1;
        self.skip_ws();
        if self.take(b']') {
            return Ok(());
        }
        let mut index = 0usize;
        loop {
            let child = format!("{path}/{index}");
            self.value(&child, &format!("Item {}", index + 1))?;
            index += 1;
            self.skip_ws();
            if self.take(b']') {
                break;
            }
            if !self.take(b',') {
                return Err("Values unavailable: JSON array positions are invalid.".to_string());
            }
        }
        Ok(())
    }

    fn string_end(&mut self) -> Result<usize, String> {
        if !self.take(b'"') {
            return Err("Values unavailable: expected a JSON string.".to_string());
        }
        let mut escaped = false;
        while let Some(byte) = self.bytes.get(self.cursor).copied() {
            self.cursor += 1;
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                return Ok(self.cursor);
            }
        }
        Err("Values unavailable: unterminated JSON string.".to_string())
    }

    fn push(
        &mut self,
        path: &str,
        label: &str,
        kind: &str,
        display: String,
        start: usize,
        end: usize,
    ) {
        if self.values.len() >= MAX_EDITABLE_VALUES {
            return;
        }
        self.values.push(EditableValue {
            id: format!("json:{start}:{end}"),
            path: path.to_string(),
            label: label.to_string(),
            kind: kind.to_string(),
            display_value: display,
            raw_value: self.source[start..end].to_string(),
            start_byte: start as u64,
            end_byte: end as u64,
        });
    }

    fn skip_ws(&mut self) {
        while matches!(
            self.bytes.get(self.cursor),
            Some(b' ' | b'\n' | b'\r' | b'\t')
        ) {
            self.cursor += 1;
        }
    }

    fn take(&mut self, expected: u8) -> bool {
        if self.bytes.get(self.cursor) == Some(&expected) {
            self.cursor += 1;
            true
        } else {
            false
        }
    }
}

fn extract_json_values(source: &str) -> Result<Vec<EditableValue>, String> {
    serde_json::from_str::<serde_json::Value>(source)
        .map_err(|error| format!("Values unavailable: invalid JSON ({error})."))?;
    JsonScanner::new(source).scan()
}

fn extract_toml_values(source: &str) -> Result<Vec<EditableValue>, String> {
    let document = toml_edit::ImDocument::parse(source)
        .map_err(|error| format!("Values unavailable: invalid TOML ({error})."))?;
    let mut values = Vec::new();
    collect_toml_item(document.as_item(), source, "$", "Root", &mut values);
    Ok(values)
}

fn collect_toml_item(
    item: &TomlItem,
    source: &str,
    path: &str,
    label: &str,
    values: &mut Vec<EditableValue>,
) {
    if values.len() >= MAX_EDITABLE_VALUES {
        return;
    }
    match item {
        TomlItem::Value(value) => collect_toml_value(value, source, path, label, values),
        TomlItem::Table(table) => {
            for (key, child) in table.iter() {
                collect_toml_item(child, source, &format!("{path}.{key}"), key, values);
            }
        }
        TomlItem::ArrayOfTables(tables) => {
            for (index, table) in tables.iter().enumerate() {
                collect_toml_item(
                    &TomlItem::Table(table.clone()),
                    source,
                    &format!("{path}[{index}]"),
                    &format!("Item {}", index + 1),
                    values,
                );
            }
        }
        TomlItem::None => {}
    }
}

fn collect_toml_value(
    value: &TomlValue,
    source: &str,
    path: &str,
    label: &str,
    values: &mut Vec<EditableValue>,
) {
    match value {
        TomlValue::Array(array) => {
            for (index, child) in array.iter().enumerate() {
                collect_toml_value(
                    child,
                    source,
                    &format!("{path}[{index}]"),
                    &format!("Item {}", index + 1),
                    values,
                );
            }
        }
        TomlValue::InlineTable(table) => {
            for (key, child) in table.iter() {
                collect_toml_value(child, source, &format!("{path}.{key}"), key, values);
            }
        }
        TomlValue::String(_)
        | TomlValue::Integer(_)
        | TomlValue::Float(_)
        | TomlValue::Boolean(_) => {
            let Some(span) = value.span() else { return };
            let Some(raw) = source.get(span.clone()) else {
                return;
            };
            let (kind, display) = match value {
                TomlValue::String(value) => ("string", value.value().clone()),
                TomlValue::Integer(value) => ("number", value.value().to_string()),
                TomlValue::Float(value) => ("number", value.value().to_string()),
                TomlValue::Boolean(value) => ("boolean", value.value().to_string()),
                _ => return,
            };
            if values.len() < MAX_EDITABLE_VALUES {
                values.push(EditableValue {
                    id: format!("toml:{}:{}", span.start, span.end),
                    path: path.to_string(),
                    label: label.to_string(),
                    kind: kind.to_string(),
                    display_value: display,
                    raw_value: raw.to_string(),
                    start_byte: span.start as u64,
                    end_byte: span.end as u64,
                });
            }
        }
        TomlValue::Datetime(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(value: &EditableValue, hash: &str, new_value: &str) -> ValueEditRequest {
        ValueEditRequest {
            value_id: value.id.clone(),
            expected_source_hash: hash.to_string(),
            expected_raw_value: value.raw_value.clone(),
            new_value: new_value.to_string(),
        }
    }

    #[test]
    fn json_edit_changes_only_the_selected_scalar_and_remains_valid() {
        let source =
            "{\n  \"title\": \"Vibe \\\"lab\\\"\",\n  \"enabled\": false,\n  \"count\": 3\n}\n";
        let set = extract_values(4, "settings.json", source).unwrap();
        let value = set
            .values
            .iter()
            .find(|value| value.path == "$/title")
            .unwrap();
        let (edited, changed) = apply_value_to_source(
            source,
            &set,
            &request(value, &set.source_hash, "Code Hangar"),
        )
        .unwrap();
        assert!(edited.contains("\"title\": \"Code Hangar\""));
        assert!(edited.contains("\"enabled\": false"));
        assert_eq!(changed.display_value, "Code Hangar");
        serde_json::from_str::<serde_json::Value>(&edited).unwrap();
    }

    #[test]
    fn minified_json_is_refused_but_short_one_line_config_is_accepted() {
        let compact = r#"{"enabled":true,"retries":3}"#;
        let values = extract_values(5, "settings.json", compact).unwrap();
        assert_eq!(values.values.len(), 2);

        let entries = (0..80)
            .map(|index| format!(r#""key_{index}":{index}"#))
            .collect::<Vec<_>>()
            .join(",");
        let minified = format!("{{{entries}}}");
        assert!(minified.len() >= MINIFIED_LINE_BYTES);
        let error = extract_values(5, "bundle.json", &minified).unwrap_err();
        assert!(error.contains("minified"), "{error}");
        let error = validate_content_after_edit("bundle.json", &minified).unwrap_err();
        assert!(error.contains("minified"), "{error}");
    }

    #[test]
    fn toml_edit_preserves_comments_and_changes_only_the_selected_value() {
        let source = "# keep me\ntitle = \"Demo\" # inline\nenabled = false\ncount = 3\n";
        let set = extract_values(9, "settings.toml", source).unwrap();
        let value = set
            .values
            .iter()
            .find(|value| value.path == "$.enabled")
            .unwrap();
        let (edited, _) =
            apply_value_to_source(source, &set, &request(value, &set.source_hash, "true")).unwrap();
        assert_eq!(
            edited,
            "# keep me\ntitle = \"Demo\" # inline\nenabled = true\ncount = 3\n"
        );
        toml_edit::ImDocument::parse(edited).unwrap();
    }

    #[test]
    fn stale_hash_and_stale_raw_value_are_refused() {
        let source = "{\"count\": 3}";
        let set = extract_values(1, "config.json", source).unwrap();
        let value = &set.values[0];
        let mut stale_hash = request(value, "old", "4");
        assert!(apply_value_to_source(source, &set, &stale_hash)
            .unwrap_err()
            .contains("changed on disk"));
        stale_hash.expected_source_hash = set.source_hash.clone();
        stale_hash.expected_raw_value = "2".to_string();
        assert!(apply_value_to_source(source, &set, &stale_hash)
            .unwrap_err()
            .contains("value changed"));
    }

    #[test]
    fn source_values_are_exact_and_skip_module_specifiers() {
        let source = "import x from 'library';\nconst title = \"Hello\";\nconst enabled = true;\nconst delta = -12.5;\n";
        let set = extract_values(7, "screen.ts", source).unwrap();
        assert!(!set
            .values
            .iter()
            .any(|value| value.display_value == "library"));
        assert!(set
            .values
            .iter()
            .any(|value| value.display_value == "Hello"));
        assert!(set.values.iter().any(|value| value.display_value == "true"));
        let number = set
            .values
            .iter()
            .find(|value| value.display_value == "-12.5")
            .unwrap();
        let (edited, _) =
            apply_value_to_source(source, &set, &request(number, &set.source_hash, "-3.25"))
                .unwrap();
        assert!(edited.contains("const delta = -3.25;"));
        assert!(edited.contains("const title = \"Hello\";"));
    }

    #[test]
    fn minified_source_is_refused() {
        let source = (0..80)
            .map(|index| format!("const value{index}={index};"))
            .collect::<String>();
        assert!(source.len() >= MINIFIED_LINE_BYTES);
        let error = extract_values(7, "bundle.js", &source).unwrap_err();
        assert!(error.contains("minified"), "{error}");
        let error = validate_content_after_edit("bundle.js", &source).unwrap_err();
        assert!(error.contains("minified"), "{error}");
    }

    #[test]
    fn source_numbers_require_well_formed_digit_separators() {
        for valid in ["0", "-12.5", "1_000", "0xFF_A0", "6.02e23", "1e-3"] {
            assert!(safe_source_number(valid), "expected {valid} to be valid");
        }
        for invalid in [
            "1__2", "1_", "1_.2", "1._2", "1e_2", "1e+_2", "0x_FF", "0xFF__A0",
        ] {
            assert!(
                !safe_source_number(invalid),
                "expected {invalid} to be invalid"
            );
        }

        let source = "const count = 12;\n";
        let set = extract_values(11, "counter.ts", source).unwrap();
        let number = set
            .values
            .iter()
            .find(|value| value.display_value == "12")
            .unwrap();
        let error = apply_value_to_source(source, &set, &request(number, &set.source_hash, "1__2"))
            .unwrap_err();
        assert!(error.contains("plain decimal or hexadecimal"), "{error}");
    }

    #[test]
    fn css_hex_colour_is_exposed_and_validated() {
        let source = "#face { color: #00ff88; border-color: #fff; }\n";
        let set = extract_values(8, "theme.css", source).unwrap();
        let colour = set
            .values
            .iter()
            .find(|value| value.display_value == "#00ff88")
            .unwrap();
        let (edited, _) =
            apply_value_to_source(source, &set, &request(colour, &set.source_hash, "#123abc"))
                .unwrap();
        assert_eq!(edited, "#face { color: #123abc; border-color: #fff; }\n");
        assert!(!set
            .values
            .iter()
            .any(|value| value.display_value == "#face"));
        assert!(
            apply_value_to_source(source, &set, &request(colour, &set.source_hash, "red"))
                .unwrap_err()
                .contains("hex colour")
        );
    }

    #[test]
    fn source_validity_guard_refuses_unterminated_result() {
        assert!(
            validate_content_after_edit("broken.ts", "const label = \"broken;\n")
                .unwrap_err()
                .contains("not terminated")
        );
    }

    #[test]
    fn source_validity_guard_is_lexical_not_a_language_compiler() {
        validate_content_after_edit(
            "incomplete.ts",
            "const enabled = true;\nfunction pending(\n",
        )
        .unwrap();
    }

    #[test]
    fn rust_lifetimes_and_raw_strings_are_not_mistaken_for_editable_text() {
        let source = "fn borrow<'a>(value: &'a str) -> &'a str {\n    let raw = r#\"not \\\" UI\"#;\n    let label = \"Visible\";\n    label\n}\n";
        let set = extract_values(10, "screen.rs", source).unwrap();
        assert_eq!(
            set.values
                .iter()
                .filter(|value| value.kind == "string")
                .map(|value| value.display_value.as_str())
                .collect::<Vec<_>>(),
            vec!["Visible"]
        );
    }

    fn assert_string_round_trip(extension: &str, raw: &str, expected: &str) {
        let source = format!("label = {raw};\r\nenabled = true;\r\n");
        let set = extract_values(20, &format!("source.{extension}"), &source).unwrap();
        let value = set
            .values
            .iter()
            .find(|value| value.kind == "string")
            .unwrap_or_else(|| panic!("missing editable string: {extension} {raw:?}"));
        assert_eq!(value.display_value, expected, "{extension} {raw:?}");
        let changed_text = format!("{expected}!");
        let (edited, changed) = apply_value_to_source(
            &source,
            &set,
            &request(value, &set.source_hash, &changed_text),
        )
        .unwrap();
        assert_eq!(changed.display_value, changed_text, "{extension} {raw:?}");
        assert_eq!(
            &edited[..value.start_byte as usize],
            &source[..value.start_byte as usize]
        );
        assert_eq!(
            &edited[changed.end_byte as usize..],
            &source[value.end_byte as usize..]
        );
    }

    #[test]
    fn strings_javascript_unicode_escapes_are_decoded_and_round_trip() {
        for (raw, expected) in [
            (r#""\u00e7""#, "ç"),
            (r#""\uD83D\uDE80""#, "🚀"),
            (r#""\u{1F680}""#, "🚀"),
            (r#""\xE7""#, "ç"),
            (r#""\é""#, "é"),
            (r#"`cost: \${value}`"#, "cost: ${value}"),
        ] {
            assert_string_round_trip("ts", raw, expected);
        }
    }

    #[test]
    fn strings_plain_javascript_templates_after_keywords_remain_editable() {
        for keyword in [
            "return",
            "throw",
            "void",
            "typeof",
            "delete",
            "case",
            "in",
            "instanceof",
        ] {
            let source = match keyword {
                "case" => "switch (value) { case `Hello`: break; }\n".to_string(),
                "in" | "instanceof" => format!("const result = value {keyword} `Hello`;\n"),
                _ => format!("function example() {{ {keyword} `Hello`; }}\n"),
            };
            let set = extract_values(29, "source.ts", &source).unwrap();
            let value = set
                .values
                .iter()
                .find(|value| value.kind == "string")
                .unwrap();
            assert_eq!(value.display_value, "Hello", "{keyword}");
            let (edited, changed) =
                apply_value_to_source(&source, &set, &request(value, &set.source_hash, "Hello!"))
                    .unwrap();
            assert_eq!(changed.display_value, "Hello!");
            assert_eq!(edited, source.replace("`Hello`", "`Hello!`"));
        }
        for tag in [
            "String.raw",
            "tag",
            "tag()",
            "tags[0]",
            "object.return",
            "object.await",
        ] {
            let source = format!("const raw = {tag}`Hello`;\nconst title = \"Visible\";\n");
            let set = extract_values(29, "source.ts", &source).unwrap();
            assert_eq!(
                set.values
                    .iter()
                    .filter(|value| value.kind == "string")
                    .map(|value| value.display_value.as_str())
                    .collect::<Vec<_>>(),
                vec!["Visible"],
                "{tag}"
            );
        }
    }

    #[test]
    fn strings_javascript_tag_after_comment_is_not_a_plain_template() {
        for tag in [
            "String.raw /* note */",
            "String.raw /* embedded /* marker is comment text */",
            "String.raw // note!\n",
            "tag() /* note */",
            "tags[0] /* note */",
            "object. /* note */ return /* note */",
        ] {
            let source = format!(
                "const raw = {tag} `\\u00e7`;\nconst title = \"Visible\";\nconst enabled = true;\n"
            );
            validate_content_after_edit("source.js", &source).unwrap();
            let set = extract_values(30, "source.js", &source).unwrap();
            assert!(set.values.iter().any(|value| value.kind == "boolean"));
            assert_eq!(
                set.values
                    .iter()
                    .filter(|value| value.kind == "string")
                    .map(|value| value.display_value.as_str())
                    .collect::<Vec<_>>(),
                vec!["Visible"],
                "the tag must not be exposed as decoded text: {tag}"
            );
        }
        let source = "function example() { return /* note */ `Hello`; }\n";
        let set = extract_values(30, "source.js", source).unwrap();
        assert_eq!(
            set.values
                .iter()
                .filter(|value| value.kind == "string")
                .map(|value| value.display_value.as_str())
                .collect::<Vec<_>>(),
            vec!["Hello"]
        );
    }

    #[test]
    fn strings_javascript_of_identifier_remains_a_tag() {
        let source = concat!(
            "const of = String.raw;\n",
            "const raw = of`\\u00e7`;\n",
            "const title = \"Visible\";\n",
            "const enabled = true;\n",
        );
        validate_content_after_edit("source.js", source).unwrap();
        let set = extract_values(31, "source.js", source).unwrap();
        assert!(set.values.iter().any(|value| value.kind == "boolean"));
        assert_eq!(
            set.values
                .iter()
                .filter(|value| value.kind == "string")
                .map(|value| value.display_value.as_str())
                .collect::<Vec<_>>(),
            vec!["Visible"],
            "of is an identifier here, not the contextual token in a for-of statement"
        );
    }

    #[test]
    fn strings_javascript_await_and_yield_identifiers_remain_tags() {
        // These names may be identifiers in classic, non-strict scripts.
        // Without module/function scope parsing, do not guess that they are operators.
        for identifier in ["await", "yield"] {
            let source = format!("var {identifier} = String.raw;\nvar raw = {identifier}`\\u00e7`;\nvar title = \"Visible\";\nvar enabled = true;\n");
            validate_content_after_edit("source.js", &source).unwrap();
            let set = extract_values(32, "source.js", &source).unwrap();
            assert!(set.values.iter().any(|value| value.kind == "boolean"));
            assert_eq!(
                set.values
                    .iter()
                    .filter(|value| value.kind == "string")
                    .map(|value| value.display_value.as_str())
                    .collect::<Vec<_>>(),
                vec!["Visible"],
                "{identifier}"
            );
        }
    }

    #[test]
    fn strings_javascript_unicode_identifier_continuations_remain_tags() {
        let mut exposed = Vec::new();
        for (name, suffix) in [
            ("combining acute", '\u{301}'),
            ("ZWNJ", '\u{200c}'),
            ("ZWJ", '\u{200d}'),
        ] {
            // Insert the actual UTF-8 character into source, not a JS escape.
            let identifier = format!("tag{suffix}");
            let source = format!("const {identifier} = String.raw;\nconst raw = {identifier}`\\u00e7`;\nconst title = \"Visible\";\n");
            validate_content_after_edit("source.js", &source).unwrap();
            let set = extract_values(33, "source.js", &source).unwrap();
            let strings = set
                .values
                .iter()
                .filter(|value| value.kind == "string")
                .map(|value| value.display_value.clone())
                .collect::<Vec<_>>();
            if strings != ["Visible"] {
                exposed.push((name, strings));
            }
        }
        assert!(
            exposed.is_empty(),
            "Unicode continuation was mistaken for a delimiter: {exposed:?}"
        );
    }

    #[test]
    fn strings_unrepresentable_escapes_skip_only_that_literal() {
        for (extension, raw) in [
            ("ts", r#""\uD800""#),
            ("ts", r#""\uDE80""#),
            ("ts", r#""\u{110000}""#),
            ("ts", r#""\uZZZZ""#),
            ("ts", r#""\123""#),
            ("py", r#""\N{SNOWMAN}""#),
            ("rs", r#""\xFF""#),
            ("rs", r#""\u0041""#),
            ("go", r#""\xFF""#),
            ("go", r#""\q""#),
            ("java", r#""\u0022""#),
        ] {
            let source = format!("label = {raw};\ncount = 42;\nother = \"Visible\";\n");
            let set = extract_values(21, &format!("source.{extension}"), &source).unwrap();
            assert_eq!(
                set.values
                    .iter()
                    .filter(|value| value.kind == "string")
                    .map(|value| value.display_value.as_str())
                    .collect::<Vec<_>>(),
                vec!["Visible"],
                "{extension} {raw:?}"
            );
            assert!(set.values.iter().any(|value| value.display_value == "42"));
        }
    }

    #[test]
    fn strings_escape_semantics_are_language_specific() {
        for (extension, raw, expected) in [
            ("py", r#""\u00e7\U0001F680""#, "ç🚀"),
            ("rs", r#""\u{e7}\u{1F680}\x41""#, "ç🚀A"),
            ("go", r#""\u00e7\U0001F680\x41""#, "ç🚀A"),
            ("css", r#""\41 \u0041""#, "Au0041"),
            ("css", r#""\n""#, "n"),
            ("ts", r#""\n""#, "\n"),
            ("py", r#""\n""#, "\n"),
            ("rs", r#""\n""#, "\n"),
            ("go", r#""\n""#, "\n"),
        ] {
            assert_string_round_trip(extension, raw, expected);
        }
    }

    #[test]
    fn strings_line_continuations_do_not_invent_content() {
        for ending in ["\n", "\r\n", "\r"] {
            for extension in ["ts", "py", "css"] {
                assert_string_round_trip(extension, &format!("\"a\\{ending}b\""), "ab");
            }
        }
        assert_string_round_trip("ts", "`a\r\nb\rc`", "a\nb\nc");
        assert_string_round_trip("rs", "\"a\\\r\n  \t b\"", "ab");
        let source = "label = \"a\\\nb\";\ncount = 42;\n";
        let set = extract_values(22, "source.go", source).unwrap();
        assert!(set.values.iter().all(|value| value.kind != "string"));
        assert!(set.values.iter().any(|value| value.display_value == "42"));
    }

    #[test]
    fn strings_common_text_remains_editable_for_every_source_language() {
        for extension in [
            "ts", "py", "rs", "go", "c", "cpp", "java", "kt", "cs", "css", "scss",
        ] {
            assert_string_round_trip(
                extension,
                r#""Olé 日本語 \\\"quoted\"""#,
                "Olé 日本語 \\\"quoted\"",
            );
        }
        assert_string_round_trip("kt", r#""cost: \$5""#, "cost: $5");
    }

    #[test]
    fn strings_go_raw_boundaries_ignore_backslashes_and_template_syntax() {
        let source = "package main\r\nvar raw = `literal ${value} \\`\r\nvar title = \"Visible\"\r\nvar count = 42\r\n";
        let set = extract_values(23, "source.go", source).unwrap();
        assert_eq!(
            set.values
                .iter()
                .filter(|value| value.kind == "string")
                .map(|value| value.display_value.as_str())
                .collect::<Vec<_>>(),
            vec!["Visible"]
        );
        assert!(set.values.iter().any(|value| value.display_value == "42"));
        assert_string_round_trip("go", r#""path\\""#, "path\\");
    }

    #[test]
    fn strings_opaque_forms_never_offer_interior_fragments() {
        for (extension, source) in [
            ("cs", "var raw = @\"a\"\"b\";\nvar title = \"Visible\";\n"),
            (
                "cpp",
                "auto raw = R\"tag(a\"b\"c)tag\";\nauto title = \"Visible\";\n",
            ),
            (
                "cpp",
                "auto raw = u8R\"tag(a\"b\"c)tag\";\nauto title = \"Visible\";\n",
            ),
            (
                "kt",
                "val raw = \"\"\"a\"b\"c\"\"\";\nval title = \"Visible\";\n",
            ),
            (
                "java",
                "var raw = \"\"\"\na\"b\"c\n\"\"\";\nvar title = \"Visible\";\n",
            ),
            (
                "cs",
                "var raw = \"\"\"\"a\"b\"\"\"c\"\"\"\";\nvar title = \"Visible\";\n",
            ),
            (
                "ts",
                "const raw = String.raw`\\n`;\nconst title = \"Visible\";\n",
            ),
        ] {
            let set = extract_values(27, &format!("source.{extension}"), source).unwrap();
            assert_eq!(
                set.values
                    .iter()
                    .filter(|value| value.kind == "string")
                    .map(|value| value.display_value.as_str())
                    .collect::<Vec<_>>(),
                vec!["Visible"],
                "{extension}: {source:?}"
            );
        }
    }

    #[test]
    fn strings_unknown_interpolation_boundaries_return_a_clear_error() {
        for (extension, source) in [
            ("cs", "var label = $\"a{Thing(\"b\")}c\";\n"),
            ("cs", "var label = $@\"a{Thing(\"b\")}c\";\n"),
            ("kt", "val label = \"a${thing(\"b\")}c\";\n"),
            ("ts", "const label = `a${thing(\"b\")}c`;\n"),
        ] {
            let error = extract_values(28, &format!("source.{extension}"), source).unwrap_err();
            assert!(error.contains("interpolat"), "{extension}: {error}");
            validate_content_after_edit(&format!("source.{extension}"), source).unwrap();
            let broken = format!("{source}label = \"unterminated");
            let error =
                validate_content_after_edit(&format!("source.{extension}"), &broken).unwrap_err();
            assert!(error.contains("not terminated"), "{extension}: {error}");
            let error = extract_values(28, &format!("source.{extension}"), &broken).unwrap_err();
            assert!(
                error.contains("not terminated"),
                "extraction must check the remaining file: {error}"
            );
        }
    }

    #[test]
    fn strings_escaped_multibyte_characters_never_split_utf8() {
        for extension in ["ts", "py", "rs", "go", "c", "java", "kt", "cs", "css"] {
            let source = "label = \"\\é\";\nother = \"Visible\";\ncount = 42;\n";
            let set = extract_values(24, &format!("source.{extension}"), source).unwrap();
            assert!(set
                .values
                .iter()
                .any(|value| value.display_value == "Visible"));
            assert!(set.values.iter().any(|value| value.display_value == "42"));
        }
        let source = "text = \"\"\"\\é\"\"\"\r\nother = \"Visible\"\r\n";
        let set = extract_values(24, "source.py", source).unwrap();
        assert_eq!(
            set.values
                .iter()
                .filter(|value| value.kind == "string")
                .map(|value| value.display_value.as_str())
                .collect::<Vec<_>>(),
            vec!["Visible"]
        );
    }

    #[test]
    fn source_line_endings_agree_for_comments_positions_and_module_prefixes() {
        for ending in ["\n", "\r\n", "\r"] {
            for (extension, comment, module, boolean) in [
                ("ts", "// Leçon", "import x from 'library';", "true"),
                ("py", "# Leçon", "from library import value", "True"),
            ] {
                let source = format!("\u{feff}{comment}{ending}{module}{ending}label = \"Visible\";{ending}enabled = {boolean};{ending}");
                let set = extract_values(25, &format!("source.{extension}"), &source).unwrap();
                assert_eq!(
                    set.values
                        .iter()
                        .filter(|value| value.kind == "string")
                        .map(|value| value.display_value.as_str())
                        .collect::<Vec<_>>(),
                    vec!["Visible"]
                );
                let text = set
                    .values
                    .iter()
                    .find(|value| value.kind == "string")
                    .unwrap();
                assert_eq!(text.path, "Line 3, column 9");
                assert_eq!(
                    set.values
                        .iter()
                        .find(|value| value.kind == "boolean")
                        .unwrap()
                        .path,
                    "Line 4, column 11"
                );
            }
            let source = format!("\u{feff}import x from 'library';{ending}label = \"Visible\";");
            let set = extract_values(26, "source.ts", &source).unwrap();
            assert_eq!(
                set.values
                    .iter()
                    .filter(|value| value.kind == "string")
                    .map(|value| value.display_value.as_str())
                    .collect::<Vec<_>>(),
                vec!["Visible"]
            );
        }
    }
}
