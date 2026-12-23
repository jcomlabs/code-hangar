//! Turning the bytes of a previewed file into the text the reader shows.
//!
//! The reader has to be honest about what it did. Valid UTF-8 is shown as
//! written. UTF-16 with a byte order mark (Windows PowerShell 5.1 `>` and
//! Notepad's "UTF-16 LE") is decoded instead of being refused as binary. A
//! legacy ANSI file with no UTF-8 in it is decoded with this PC's own ANSI code
//! page (Windows-1252 on a Western European PC) rather than shown with a
//! replacement character in place of every accented letter. Every result says
//! which of these happened, so the reader can tell the person.
//!
//! The Viewer edits UTF-8, UTF-16 with a byte order mark and the PC's ANSI code
//! page through [`decode_for_edit`] and [`encode_for_edit`]: a file is editable
//! only when its bytes decode exactly and encode back to the very same bytes,
//! and new text is saved in the file's own encoding or refused, naming the
//! characters that encoding can't hold. Project files stay UTF-8 only.

// How many bytes are sniffed for a NUL before a file without a UTF-16 byte
// order mark is called binary.
use crate::PREVIEW_SNIFF_BYTES as SNIFF_BYTES;

/// How many decoded UTF-16 characters are checked for U+0000.
const UTF16_SNIFF_CHARS: usize = 4 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// This PC's ANSI code page (Windows-1252 on a Western European PC).
    Ansi(u32),
    /// Invalid UTF-8 that also holds valid UTF-8, shown with U+FFFD for the
    /// bytes that could not be read.
    NotUtf8,
}

impl TextEncoding {
    pub(crate) fn as_str(self) -> std::borrow::Cow<'static, str> {
        match self {
            TextEncoding::Utf8 => "utf-8".into(),
            TextEncoding::Utf8Bom => "utf-8-bom".into(),
            TextEncoding::Utf16Le => "utf-16le".into(),
            TextEncoding::Utf16Be => "utf-16be".into(),
            TextEncoding::Ansi(WESTERN_EUROPEAN) => "windows-1252".into(),
            TextEncoding::Ansi(code_page) => ansi_name(code_page).into(),
            TextEncoding::NotUtf8 => "not-utf-8".into(),
        }
    }

    /// The encoding of text that is already a Rust string (a fixture body).
    pub(crate) fn of_utf8_str(text: &str) -> Self {
        if text.starts_with('\u{feff}') {
            TextEncoding::Utf8Bom
        } else {
            TextEncoding::Utf8
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DecodedText {
    Text {
        text: String,
        encoding: TextEncoding,
    },
    Binary,
}

/// Decode the bytes of a bounded preview read. `truncated` says the read
/// stopped at the preview limit, so a character cut in half at the very end is
/// a cut, not an encoding problem.
pub(crate) fn decode_preview_bytes(bytes: Vec<u8>, truncated: bool) -> DecodedText {
    // UTF-32 LE starts with the UTF-16 LE mark followed by two zero bytes. It is
    // not supported, and must not be read as UTF-16 text full of NULs.
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return DecodedText::Binary;
    }
    let utf16 = match bytes.get(..2) {
        Some([0xFF, 0xFE]) => Some(TextEncoding::Utf16Le),
        Some([0xFE, 0xFF]) => Some(TextEncoding::Utf16Be),
        _ => None,
    };
    if let Some(encoding) = utf16 {
        return decode_utf16(&bytes[2..], encoding, truncated);
    }

    let sniff_end = bytes.len().min(SNIFF_BYTES);
    if bytes[..sniff_end].contains(&0) {
        // Binary data, and UTF-16 without a byte order mark: there is no safe
        // way to tell the two apart.
        return DecodedText::Binary;
    }

    match String::from_utf8(bytes) {
        Ok(text) => {
            let encoding = TextEncoding::of_utf8_str(&text);
            DecodedText::Text { text, encoding }
        }
        Err(error) => {
            let utf8_error = error.utf8_error();
            let mut bytes = error.into_bytes();
            if truncated && utf8_error.error_len().is_none() {
                // Valid UTF-8 cut in the middle of its last character by the
                // preview limit: drop the partial character.
                bytes.truncate(utf8_error.valid_up_to());
                let text = String::from_utf8(bytes).unwrap_or_default();
                let encoding = TextEncoding::of_utf8_str(&text);
                return DecodedText::Text { text, encoding };
            }
            if !contains_valid_multibyte_utf8(&bytes) {
                let code_page = ansi_code_page();
                if let Some(text) = decode_ansi_preview(&bytes, code_page, truncated) {
                    return DecodedText::Text {
                        text,
                        encoding: TextEncoding::Ansi(code_page),
                    };
                }
            }
            DecodedText::Text {
                text: String::from_utf8_lossy(&bytes).into_owned(),
                encoding: TextEncoding::NotUtf8,
            }
        }
    }
}

fn decode_utf16(body: &[u8], encoding: TextEncoding, truncated: bool) -> DecodedText {
    let little_endian = encoding == TextEncoding::Utf16Le;
    // `chunks_exact` drops an odd trailing byte, which only a cut can leave.
    let mut units: Vec<u16> = body
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    if truncated
        && units
            .last()
            .is_some_and(|unit| (0xD800..=0xDBFF).contains(unit))
    {
        // The first half of a surrogate pair whose second half was cut off.
        units.pop();
    }
    let text = String::from_utf16_lossy(&units);
    if text
        .chars()
        .take(UTF16_SNIFF_CHARS)
        .any(|character| character == '\0')
    {
        return DecodedText::Binary;
    }
    DecodedText::Text { text, encoding }
}

/// True when the bytes hold at least one complete, valid UTF-8 character of
/// two or more bytes. A file with none is most likely a legacy code page; a
/// file with some is UTF-8 with damage, and guessing a code page would garble
/// the characters that were right.
fn contains_valid_multibyte_utf8(bytes: &[u8]) -> bool {
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => return valid.bytes().any(|byte| byte >= 0x80),
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                if rest[..valid_up_to].iter().any(|byte| *byte >= 0x80) {
                    return true;
                }
                match error.error_len() {
                    Some(length) => rest = &rest[valid_up_to + length..],
                    None => return false,
                }
            }
        }
    }
}

/// Windows-1252, the ANSI code page of a Western European Windows.
const WESTERN_EUROPEAN: u32 = 1252;
/// A PC set to "Use Unicode UTF-8 for worldwide language support" reports
/// UTF-8 as its ANSI code page: text that isn't UTF-8 has no code page there.
const UTF8_CODE_PAGE: u32 = 65001;

/// The contract name of a code page other than Windows-1252.
fn ansi_name(code_page: u32) -> String {
    format!("windows-{code_page}")
}

/// Windows-1252 as browsers decode it (the WHATWG table): 0x80–0x9F hold the
/// typographic characters, the five unassigned bytes stay C1 controls, and
/// every other byte is the Latin-1 character with the same value.
const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn decode_windows_1252(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| match byte {
            0x80..=0x9F => WINDOWS_1252_HIGH[usize::from(byte - 0x80)],
            _ => char::from(*byte),
        })
        .collect()
}

/// The exact Windows-1252 bytes of `text`, or None when a character has no
/// byte there.
fn encode_windows_1252(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|character| {
            let value = u32::from(character);
            if value < 0x80 || (0xA0..=0xFF).contains(&value) {
                return u8::try_from(value).ok();
            }
            WINDOWS_1252_HIGH
                .iter()
                .position(|high| *high == character)
                .and_then(|index| u8::try_from(0x80 + index).ok())
        })
        .collect()
}

/// The PC's own code page functions. Declared here, like the other kernel32
/// calls in this workspace, so no new `windows-sys` feature is needed.
#[cfg(windows)]
mod code_page_api {
    const MB_ERR_INVALID_CHARS: u32 = 0x0000_0008;
    const WC_NO_BEST_FIT_CHARS: u32 = 0x0000_0400;

    unsafe extern "system" {
        fn GetACP() -> u32;
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            multi_byte: *const u8,
            multi_byte_len: i32,
            wide: *mut u16,
            wide_len: i32,
        ) -> i32;
        fn WideCharToMultiByte(
            code_page: u32,
            flags: u32,
            wide: *const u16,
            wide_len: i32,
            multi_byte: *mut u8,
            multi_byte_len: i32,
            default_char: *const u8,
            used_default_char: *mut i32,
        ) -> i32;
    }

    pub(super) fn ansi_code_page() -> u32 {
        // SAFETY: GetACP takes no arguments and only reads a process setting.
        unsafe { GetACP() }
    }

    /// The UTF-16 of `bytes` in `code_page`, or None when a byte isn't valid
    /// there.
    pub(super) fn to_wide(code_page: u32, bytes: &[u8]) -> Option<Vec<u16>> {
        if bytes.is_empty() {
            return Some(Vec::new());
        }
        let length = i32::try_from(bytes.len()).ok()?;
        // SAFETY: `bytes` holds `length` readable bytes; a null output with a
        // zero length asks only for the size.
        let needed = unsafe {
            MultiByteToWideChar(
                code_page,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                length,
                std::ptr::null_mut(),
                0,
            )
        };
        if needed <= 0 {
            return None;
        }
        let mut wide = vec![0u16; usize::try_from(needed).ok()?];
        // SAFETY: `wide` holds `needed` writable UTF-16 units.
        let written = unsafe {
            MultiByteToWideChar(
                code_page,
                MB_ERR_INVALID_CHARS,
                bytes.as_ptr(),
                length,
                wide.as_mut_ptr(),
                needed,
            )
        };
        (written == needed).then_some(wide)
    }

    /// The bytes of `wide` in `code_page`, or None when a character would be
    /// replaced or approximated ("best fit") instead of written as it is.
    pub(super) fn from_wide(code_page: u32, wide: &[u16]) -> Option<Vec<u8>> {
        if wide.is_empty() {
            return Some(Vec::new());
        }
        let length = i32::try_from(wide.len()).ok()?;
        // These code pages refuse both flags; the caller's round trip still
        // catches any character they would change.
        let checked = !matches!(
            code_page,
            42 | 50220..=50229 | 52936 | 54936 | 57002..=57011 | 65000 | 65001
        );
        let flags = if checked { WC_NO_BEST_FIT_CHARS } else { 0 };
        let mut used_default = 0i32;
        let used_default_ptr: *mut i32 = if checked {
            &mut used_default
        } else {
            std::ptr::null_mut()
        };
        // SAFETY: `wide` holds `length` readable units; a null output with a
        // zero length asks only for the size; `used_default_ptr` is null or
        // points to a live i32.
        let needed = unsafe {
            WideCharToMultiByte(
                code_page,
                flags,
                wide.as_ptr(),
                length,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                used_default_ptr,
            )
        };
        if needed <= 0 {
            return None;
        }
        let mut bytes = vec![0u8; usize::try_from(needed).ok()?];
        // SAFETY: `bytes` holds `needed` writable bytes; the rest as above.
        let written = unsafe {
            WideCharToMultiByte(
                code_page,
                flags,
                wide.as_ptr(),
                length,
                bytes.as_mut_ptr(),
                needed,
                std::ptr::null(),
                used_default_ptr,
            )
        };
        (written == needed && used_default == 0).then_some(bytes)
    }
}

/// This PC's ANSI code page: what Windows calls the "language for non-Unicode
/// programs" (1252 on a Western European PC). Other systems: Windows-1252.
pub fn ansi_code_page() -> u32 {
    #[cfg(windows)]
    {
        code_page_api::ansi_code_page()
    }
    #[cfg(not(windows))]
    {
        WESTERN_EUROPEAN
    }
}

/// The contract name of this PC's ANSI code page (`windows-1252`, …).
pub fn ansi_encoding_name() -> String {
    TextEncoding::Ansi(ansi_code_page()).as_str().into_owned()
}

/// `bytes` decoded exactly in `code_page`, or None when one of them isn't
/// valid there (or the code page is UTF-8, which isn't a legacy code page).
fn decode_ansi(bytes: &[u8], code_page: u32) -> Option<String> {
    if code_page == WESTERN_EUROPEAN {
        return Some(decode_windows_1252(bytes));
    }
    if code_page == UTF8_CODE_PAGE {
        return None;
    }
    #[cfg(windows)]
    {
        String::from_utf16(&code_page_api::to_wide(code_page, bytes)?).ok()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// A preview may stop inside a two-byte character of an East Asian code page.
fn decode_ansi_preview(bytes: &[u8], code_page: u32, truncated: bool) -> Option<String> {
    decode_ansi(bytes, code_page).or_else(|| match bytes.split_last() {
        Some((_, rest)) if truncated && !rest.is_empty() => decode_ansi(rest, code_page),
        _ => None,
    })
}

/// The bytes of `text` in `code_page`, only when decoding them gives back the
/// very same text.
fn encode_ansi_exact(text: &str, code_page: u32) -> Option<Vec<u8>> {
    if code_page == WESTERN_EUROPEAN {
        return encode_windows_1252(text);
    }
    #[cfg(windows)]
    {
        if code_page == UTF8_CODE_PAGE {
            return None;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let bytes = code_page_api::from_wide(code_page, &wide)?;
        (decode_ansi(&bytes, code_page)? == text).then_some(bytes)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// At most this many characters are named when text can't be saved.
const MAX_NAMED_CHARACTERS: usize = 8;

/// The characters of `text` that `code_page` can't hold, in order of first
/// appearance, at most [`MAX_NAMED_CHARACTERS`].
fn unrepresentable_in(text: &str, code_page: u32) -> Vec<char> {
    let mut checked = std::collections::HashSet::new();
    let mut missing = Vec::new();
    for character in text.chars() {
        if missing.len() >= MAX_NAMED_CHARACTERS {
            break;
        }
        if !checked.insert(character) {
            continue;
        }
        let mut buffer = [0u8; 4];
        if encode_ansi_exact(character.encode_utf8(&mut buffer), code_page).is_none() {
            missing.push(character);
        }
    }
    missing
}

/// How an editable file is stored. Its text is saved back the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditEncoding {
    Utf8,
    /// UTF-8 whose text starts with U+FEFF (kept in the text, as the reader
    /// shows it).
    Utf8Bom,
    /// UTF-16 with a byte order mark. The mark isn't part of the text (the
    /// reader doesn't show it either); saving writes it back.
    Utf16Le,
    Utf16Be,
    /// This PC's ANSI code page.
    Ansi(u32),
}

impl EditEncoding {
    /// The same name the reader reports (`utf-8`, `utf-16le`, `windows-1252`…).
    pub fn name(self) -> String {
        let encoding = match self {
            EditEncoding::Utf8 => TextEncoding::Utf8,
            EditEncoding::Utf8Bom => TextEncoding::Utf8Bom,
            EditEncoding::Utf16Le => TextEncoding::Utf16Le,
            EditEncoding::Utf16Be => TextEncoding::Utf16Be,
            EditEncoding::Ansi(code_page) => TextEncoding::Ansi(code_page),
        };
        encoding.as_str().into_owned()
    }

    pub fn is_utf8(self) -> bool {
        matches!(self, EditEncoding::Utf8 | EditEncoding::Utf8Bom)
    }
}

/// Why a file's text can't be edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditDecodeProblem {
    /// UTF-32, UTF-8 with damage, or bytes this PC's code page doesn't read.
    Unreadable,
    /// UTF-16 with an odd byte or a character whose two halves don't pair.
    BrokenUtf16,
    /// It decodes, but saving the same text wouldn't give back the same bytes.
    NoRoundTrip,
}

/// The text of a whole file, and how it is stored, for editing. Refuses
/// anything that wouldn't be saved back byte for byte unchanged.
pub fn decode_for_edit(bytes: &[u8]) -> Result<(String, EditEncoding), EditDecodeProblem> {
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return Err(EditDecodeProblem::Unreadable);
    }
    let utf16 = match bytes.get(..2) {
        Some([0xFF, 0xFE]) => Some(EditEncoding::Utf16Le),
        Some([0xFE, 0xFF]) => Some(EditEncoding::Utf16Be),
        _ => None,
    };
    if let Some(encoding) = utf16 {
        let body = &bytes[2..];
        if !body.len().is_multiple_of(2) {
            return Err(EditDecodeProblem::BrokenUtf16);
        }
        let units: Vec<u16> = body
            .chunks_exact(2)
            .map(|pair| {
                if encoding == EditEncoding::Utf16Le {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        let text = String::from_utf16(&units).map_err(|_| EditDecodeProblem::BrokenUtf16)?;
        return Ok((text, encoding));
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        let encoding = if text.starts_with('\u{feff}') {
            EditEncoding::Utf8Bom
        } else {
            EditEncoding::Utf8
        };
        return Ok((text.to_string(), encoding));
    }
    if contains_valid_multibyte_utf8(bytes) {
        return Err(EditDecodeProblem::Unreadable);
    }
    let code_page = ansi_code_page();
    let text = decode_ansi(bytes, code_page).ok_or(EditDecodeProblem::Unreadable)?;
    if encode_ansi_exact(&text, code_page).as_deref() != Some(bytes) {
        return Err(EditDecodeProblem::NoRoundTrip);
    }
    Ok((text, EditEncoding::Ansi(code_page)))
}

/// `text` stored the way `encoding` says. Err names the characters (at most
/// eight, in order) that encoding can't hold; nothing is replaced or guessed.
pub fn encode_for_edit(text: &str, encoding: EditEncoding) -> Result<Vec<u8>, Vec<char>> {
    match encoding {
        EditEncoding::Utf8 | EditEncoding::Utf8Bom => Ok(text.as_bytes().to_vec()),
        EditEncoding::Utf16Le | EditEncoding::Utf16Be => {
            let little_endian = encoding == EditEncoding::Utf16Le;
            let mut bytes = Vec::with_capacity(2 + text.len() * 2);
            bytes.extend_from_slice(if little_endian {
                &[0xFF, 0xFE]
            } else {
                &[0xFE, 0xFF]
            });
            for unit in text.encode_utf16() {
                bytes.extend(if little_endian {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            Ok(bytes)
        }
        EditEncoding::Ansi(code_page) => {
            encode_ansi_exact(text, code_page).ok_or_else(|| unrepresentable_in(text, code_page))
        }
    }
}

/// The encoding name of a file's bytes, the way the reader names it. `complete`
/// says the bytes are the whole file, so a character cut at the end is damage
/// rather than a cut read.
pub fn detect_encoding_name(bytes: &[u8], complete: bool) -> String {
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return TextEncoding::NotUtf8.as_str().into_owned();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return TextEncoding::Utf16Le.as_str().into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return TextEncoding::Utf16Be.as_str().into_owned();
    }
    let valid = match std::str::from_utf8(bytes) {
        Ok(_) => true,
        // A read cut in the middle of the last character is still UTF-8.
        Err(error) => !complete && error.error_len().is_none(),
    };
    let encoding = if valid {
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            TextEncoding::Utf8Bom
        } else {
            TextEncoding::Utf8
        }
    } else if contains_valid_multibyte_utf8(bytes) {
        TextEncoding::NotUtf8
    } else {
        let code_page = ansi_code_page();
        if decode_ansi_preview(bytes, code_page, !complete).is_some() {
            TextEncoding::Ansi(code_page)
        } else {
            TextEncoding::NotUtf8
        }
    };
    encoding.as_str().into_owned()
}

/// Up to `limit` bytes of `reader`, and whether it held more. One `read()`
/// call may return less than the file holds (network shares, some filter
/// drivers), so this reads until the limit or the end: a short read is never
/// shown, or offered as the baseline for an edit, as the whole file, and never
/// cuts a character that the decoder then calls "not UTF-8".
pub(crate) fn read_bounded<R: std::io::Read>(
    reader: R,
    limit: u64,
) -> std::io::Result<(Vec<u8>, bool)> {
    use std::io::Read;
    let mut buffer = Vec::with_capacity(usize::try_from(limit).unwrap_or(0).saturating_add(1));
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut buffer)?;
    let truncated = buffer.len() as u64 > limit;
    if truncated {
        buffer.truncate(limit as usize);
    }
    Ok((buffer, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hands out at most `chunk` bytes per read() call, as a network share can.
    struct ShortReads<'a> {
        bytes: &'a [u8],
        chunk: usize,
    }

    impl std::io::Read for ShortReads<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let count = self.chunk.min(out.len()).min(self.bytes.len());
            out[..count].copy_from_slice(&self.bytes[..count]);
            self.bytes = &self.bytes[count..];
            Ok(count)
        }
    }

    #[test]
    fn a_short_read_is_not_mistaken_for_the_whole_file() {
        let text = "Résumé — ✓ done\n".repeat(50);
        // A first chunk of 7 bytes ends inside the second "é".
        let reader = ShortReads {
            bytes: text.as_bytes(),
            chunk: 7,
        };
        let (bytes, truncated) = read_bounded(reader, 1024 * 1024).unwrap();
        assert!(!truncated);
        assert_eq!(bytes, text.as_bytes());
        let (decoded, encoding) = text_of(decode_preview_bytes(bytes, truncated));
        assert_eq!(decoded, text);
        assert_eq!(encoding, TextEncoding::Utf8);
    }

    #[test]
    fn a_bounded_read_stops_at_the_limit_and_says_so() {
        let text = "abcdef".repeat(10);
        let reader = ShortReads {
            bytes: text.as_bytes(),
            chunk: 4,
        };
        let (bytes, truncated) = read_bounded(reader, 10).unwrap();
        assert!(truncated);
        assert_eq!(bytes, &text.as_bytes()[..10]);

        let exact = ShortReads {
            bytes: &text.as_bytes()[..10],
            chunk: 3,
        };
        let (bytes, truncated) = read_bounded(exact, 10).unwrap();
        assert!(!truncated);
        assert_eq!(bytes.len(), 10);
    }

    fn text_of(decoded: DecodedText) -> (String, TextEncoding) {
        match decoded {
            DecodedText::Text { text, encoding } => (text, encoding),
            DecodedText::Binary => panic!("expected text"),
        }
    }

    fn utf16(text: &str, little_endian: bool) -> Vec<u8> {
        let mut bytes = if little_endian {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in text.encode_utf16() {
            bytes.extend(if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        bytes
    }

    #[test]
    fn utf8_is_shown_as_written_and_a_bom_is_reported() {
        assert_eq!(
            text_of(decode_preview_bytes(b"# Title".to_vec(), false)),
            ("# Title".to_string(), TextEncoding::Utf8)
        );
        assert_eq!(
            text_of(decode_preview_bytes(b"\xEF\xBB\xBF# Title".to_vec(), false)),
            ("\u{feff}# Title".to_string(), TextEncoding::Utf8Bom)
        );
        assert_eq!(
            text_of(decode_preview_bytes(
                "Größenangabe".as_bytes().to_vec(),
                false
            ))
            .1,
            TextEncoding::Utf8
        );
    }

    #[test]
    fn utf16_with_a_mark_is_decoded_in_both_byte_orders() {
        for little_endian in [true, false] {
            let (text, encoding) = text_of(decode_preview_bytes(
                utf16("# Notes été 😀\r\n", little_endian),
                false,
            ));
            assert_eq!(text, "# Notes été 😀\r\n");
            assert_eq!(
                encoding,
                if little_endian {
                    TextEncoding::Utf16Le
                } else {
                    TextEncoding::Utf16Be
                }
            );
        }
    }

    #[test]
    fn utf16_without_a_mark_utf32_and_nul_text_stay_binary() {
        let mut no_mark = utf16("# Notes", true);
        no_mark.drain(..2);
        assert_eq!(decode_preview_bytes(no_mark, false), DecodedText::Binary);
        let utf32 = [0xFF, 0xFE, 0x00, 0x00, b'#', 0, 0, 0].to_vec();
        assert_eq!(decode_preview_bytes(utf32, false), DecodedText::Binary);
        assert_eq!(
            decode_preview_bytes(utf16("a\0b", true), false),
            DecodedText::Binary
        );
        assert_eq!(
            decode_preview_bytes(b"PNG\0\x01\x02".to_vec(), false),
            DecodedText::Binary
        );
    }

    #[test]
    fn a_cut_utf16_read_drops_the_half_character() {
        let mut bytes = utf16("ab😀", true);
        bytes.truncate(bytes.len() - 2); // second half of the surrogate pair
        let (text, _) = text_of(decode_preview_bytes(bytes.clone(), true));
        assert_eq!(text, "ab");
        bytes.truncate(bytes.len() - 1); // an odd byte
        let (text, _) = text_of(decode_preview_bytes(bytes, true));
        assert_eq!(text, "ab");
    }

    #[test]
    fn legacy_ansi_text_is_decoded_with_this_pcs_code_page() {
        let bytes = b"Gr\xF6\xDFenangabe \x93quoted\x94 \x80".to_vec();
        assert_eq!(
            decode_ansi(&bytes, WESTERN_EUROPEAN).as_deref(),
            Some("Größenangabe \u{201C}quoted\u{201D} €")
        );
        let (text, encoding) = text_of(decode_preview_bytes(bytes, false));
        assert_eq!(encoding, TextEncoding::Ansi(ansi_code_page()));
        if ansi_code_page() == WESTERN_EUROPEAN {
            assert_eq!(text, "Größenangabe \u{201C}quoted\u{201D} €");
        }
    }

    #[test]
    fn damaged_utf8_is_shown_with_replacement_characters_and_says_so() {
        let (text, encoding) = text_of(decode_preview_bytes(
            b"Gr\xC3\xB6\xC3\x9Fenangabe \xE7 broken".to_vec(),
            false,
        ));
        assert_eq!(text, "Größenangabe \u{FFFD} broken");
        assert_eq!(encoding, TextEncoding::NotUtf8);
    }

    #[test]
    fn a_read_cut_mid_character_is_trimmed_not_flagged() {
        let mut bytes = "é".repeat(10).into_bytes();
        bytes.pop();
        let (text, encoding) = text_of(decode_preview_bytes(bytes.clone(), true));
        assert_eq!(text, "é".repeat(9));
        assert!(!text.contains('\u{FFFD}'));
        assert_eq!(encoding, TextEncoding::Utf8);
        // The same bytes from a whole (not cut) file are damage, not a cut.
        let (_, encoding) = text_of(decode_preview_bytes(bytes, false));
        assert_eq!(encoding, TextEncoding::NotUtf8);
    }

    #[test]
    fn every_encoding_has_its_contract_name() {
        let names: Vec<String> = [
            TextEncoding::Utf8,
            TextEncoding::Utf8Bom,
            TextEncoding::Utf16Le,
            TextEncoding::Utf16Be,
            TextEncoding::Ansi(1252),
            TextEncoding::NotUtf8,
        ]
        .iter()
        .map(|encoding| encoding.as_str().into_owned())
        .collect();
        assert_eq!(
            names,
            [
                "utf-8",
                "utf-8-bom",
                "utf-16le",
                "utf-16be",
                "windows-1252",
                "not-utf-8"
            ]
        );
        assert_eq!(TextEncoding::Ansi(1251).as_str(), "windows-1251");
        assert_eq!(EditEncoding::Ansi(1252).name(), "windows-1252");
        assert_eq!(EditEncoding::Utf16Be.name(), "utf-16be");
    }

    // --- editing ------------------------------------------------------------

    #[test]
    fn every_editable_encoding_saves_back_the_same_bytes() {
        let samples: Vec<(Vec<u8>, EditEncoding)> = vec![
            (b"# Plan\r\nok\n".to_vec(), EditEncoding::Utf8),
            (b"\xEF\xBB\xBF# Plan\r\n".to_vec(), EditEncoding::Utf8Bom),
            (utf16("# Notes été 😀\r\n", true), EditEncoding::Utf16Le),
            (utf16("# Notes été 😀\r\n", false), EditEncoding::Utf16Be),
            (utf16("", true), EditEncoding::Utf16Le),
        ];
        for (bytes, expected) in samples {
            let (text, encoding) = decode_for_edit(&bytes).unwrap();
            assert_eq!(encoding, expected);
            assert_eq!(encode_for_edit(&text, encoding).unwrap(), bytes);
        }
        // UTF-16 text doesn't carry the mark; saving writes it back.
        let (text, _) = decode_for_edit(&utf16("ab", true)).unwrap();
        assert_eq!(text, "ab");
    }

    #[test]
    fn windows_1252_round_trips_every_byte_and_names_what_it_cant_hold() {
        let every_byte: Vec<u8> = (1u8..=255).collect();
        let text = decode_windows_1252(&every_byte);
        assert_eq!(encode_windows_1252(&text).unwrap(), every_byte);
        assert_eq!(
            encode_ansi_exact("Größenangabe \u{201C}quoted\u{201D} €", WESTERN_EUROPEAN).unwrap(),
            b"Gr\xF6\xDFenangabe \x93quoted\x94 \x80"
        );
        assert_eq!(
            unrepresentable_in(
                "ok \u{2713} and 😀 and \u{2713} again \u{3A9}",
                WESTERN_EUROPEAN
            ),
            vec!['\u{2713}', '😀', '\u{3A9}']
        );
        assert_eq!(
            encode_for_edit("ok \u{2713}", EditEncoding::Ansi(WESTERN_EUROPEAN)).unwrap_err(),
            vec!['\u{2713}']
        );
        let many: String = ('\u{100}'..='\u{17F}').collect();
        assert_eq!(
            unrepresentable_in(&many, WESTERN_EUROPEAN).len(),
            MAX_NAMED_CHARACTERS
        );
    }

    #[test]
    fn this_pcs_code_page_is_edited_only_when_it_round_trips() {
        let bytes = b"Gr\xF6\xDFenangabe\r\n".to_vec();
        let code_page = ansi_code_page();
        match decode_for_edit(&bytes) {
            Ok((text, encoding)) => {
                assert_eq!(encoding, EditEncoding::Ansi(code_page));
                assert_eq!(encode_for_edit(&text, encoding).unwrap(), bytes);
                if code_page == WESTERN_EUROPEAN {
                    assert_eq!(text, "Größenangabe\r\n");
                }
            }
            // A PC set to UTF-8, or an East Asian code page where these bytes
            // don't form characters: read-only, never guessed.
            Err(problem) => assert_ne!(code_page, WESTERN_EUROPEAN, "{problem:?}"),
        }
        // Damaged UTF-8 and UTF-32 are never editable.
        assert_eq!(
            decode_for_edit(b"caf\xC3\xA9 \xE7").unwrap_err(),
            EditDecodeProblem::Unreadable
        );
        assert_eq!(
            decode_for_edit(&[0xFF, 0xFE, 0, 0, b'a', 0, 0, 0]).unwrap_err(),
            EditDecodeProblem::Unreadable
        );
    }

    #[test]
    fn broken_utf16_stays_read_only() {
        let mut odd = utf16("ab", true);
        odd.push(b'x');
        assert_eq!(
            decode_for_edit(&odd).unwrap_err(),
            EditDecodeProblem::BrokenUtf16
        );
        // A first half of a character with no second half.
        let lone = [0xFF, 0xFE, 0x3D, 0xD8, b'a', 0x00];
        assert_eq!(
            decode_for_edit(&lone).unwrap_err(),
            EditDecodeProblem::BrokenUtf16
        );
    }

    #[test]
    fn encodings_are_detected_with_the_names_the_reader_uses() {
        assert_eq!(detect_encoding_name(b"plain", true), "utf-8");
        assert_eq!(detect_encoding_name(b"\xEF\xBB\xBFbom", true), "utf-8-bom");
        assert_eq!(detect_encoding_name(b"\xFF\xFEh\x00", true), "utf-16le");
        assert_eq!(detect_encoding_name(b"\xFE\xFF\x00h", true), "utf-16be");
        assert_eq!(detect_encoding_name(b"\xFF\xFE\x00\x00", true), "not-utf-8");
        if ansi_code_page() == WESTERN_EUROPEAN {
            assert_eq!(
                detect_encoding_name(b"Gr\xF6\xDFenangabe", true),
                "windows-1252"
            );
        }
        assert_eq!(
            ansi_encoding_name(),
            TextEncoding::Ansi(ansi_code_page()).as_str()
        );
    }

    #[cfg(windows)]
    #[test]
    fn another_code_page_is_decoded_and_encoded_exactly_by_windows() {
        // Windows-1251 (Cyrillic) is installed on every Windows.
        let bytes = b"\xCF\xF0\xE8\xE2\xE5\xF2".to_vec();
        let text = decode_ansi(&bytes, 1251).unwrap();
        assert_eq!(text, "\u{41F}\u{440}\u{438}\u{432}\u{435}\u{442}");
        assert_eq!(encode_ansi_exact(&text, 1251).unwrap(), bytes);
        // "é" has no byte in Windows-1251; no best-fit "e" is written.
        assert!(encode_ansi_exact("caf\u{e9}", 1251).is_none());
        assert_eq!(unrepresentable_in("caf\u{e9}", 1251), vec!['\u{e9}']);
        // Shift-JIS: a lead byte with no second byte is not valid text.
        assert!(decode_ansi(b"\x82", 932).is_none());
        assert_eq!(
            decode_ansi_preview(b"ab\x82", 932, true).as_deref(),
            Some("ab")
        );
    }
}
