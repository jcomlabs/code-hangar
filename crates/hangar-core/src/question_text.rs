//! Names, paths and other people's text as a Windows question shows them.
//!
//! A question the person answers must read the way it was written. So nothing inside a
//! name can break its line, reverse its direction, hide characters, or push the rest of
//! the question out of sight.

/// The longest name or path shown whole.
const LONGEST_NAME: usize = 1_000;
/// The longest comment or note shown whole.
const LONGEST_BODY: usize = 4_000;
/// A run of spaces longer than this is written as its count.
const LONGEST_SPACES: usize = 8;

/// A name, a path or another short value, safe to show in a Windows question.
pub fn question_safe_text(value: &str) -> String {
    safe(value, LONGEST_NAME)
}

/// The text of a comment or a note, safe to show in a Windows question.
pub fn question_safe_body(value: &str) -> String {
    safe(value, LONGEST_BODY)
}

fn safe(value: &str, longest: usize) -> String {
    use std::fmt::Write;

    let characters: Vec<char> = value.chars().collect();
    let mut shown = String::with_capacity(value.len());
    let half = longest / 2;
    let mut index = 0;
    while index < characters.len() {
        if characters.len() > longest && index == half {
            let left_out = characters.len() - longest;
            let _ = write!(shown, " [... {left_out} more characters ...] ");
            index += left_out;
            continue;
        }
        let character = characters[index];
        if character == ' ' {
            let run = characters[index..]
                .iter()
                .take_while(|character| **character == ' ')
                .count();
            if run > LONGEST_SPACES {
                let end = if characters.len() > longest && index < half {
                    (index + run).min(half)
                } else {
                    index + run
                };
                let _ = write!(shown, " [{} spaces] ", end - index);
                index = end;
                continue;
            }
        }
        if misleads(&characters, index) {
            let _ = write!(shown, "\\u{{{:X}}}", character as u32);
        } else {
            shown.push(character);
        }
        index += 1;
    }
    shown
}

/// Whether the character at `index` can't be seen, or changes how what's around it reads.
fn misleads(characters: &[char], index: usize) -> bool {
    let character = characters[index];
    match character {
        // Joiners are part of the spelling in several scripts and of some emoji: written out
        // only where they join nothing (next to a plain letter, or at an end).
        '\u{200C}' | '\u{200D}' => {
            let joins = |at: Option<usize>| {
                at.and_then(|at| characters.get(at))
                    .is_some_and(|near| !near.is_ascii() && !invisible(*near))
            };
            !(joins(index.checked_sub(1)) && joins(index.checked_add(1)))
        }
        _ => character.is_control() || invisible(character),
    }
}

fn invisible(character: char) -> bool {
    matches!(
        character,
        // Direction marks and controls.
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{206F}'
        // Line and paragraph separators.
        | '\u{2028}' | '\u{2029}'
        // Characters with no width, and blanks that aren't a space.
        | '\u{00AD}' | '\u{034F}' | '\u{115F}' | '\u{1160}' | '\u{17B4}' | '\u{17B5}'
        | '\u{180B}'..='\u{180F}' | '\u{200B}' | '\u{2060}'..='\u{2065}' | '\u{2800}'
        | '\u{3164}' | '\u{FEFF}' | '\u{FFA0}' | '\u{FFF9}'..='\u{FFFB}'
        // Tag characters.
        | '\u{E0000}'..='\u{E007F}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_names_are_shown_as_they_are() {
        for name in [
            r"C:\Projects\My app (old)\notes  draft.md",
            "Zoë – café résumé.md",
            "\u{645}\u{6CC}\u{200C}\u{62E}\u{648}\u{627}\u{647}\u{645}",
            "\u{1F468}\u{200D}\u{1F4BB} work",
            "\u{2764}\u{FE0F}",
        ] {
            assert_eq!(question_safe_text(name), name);
        }
    }

    #[test]
    fn nothing_in_a_name_breaks_hides_or_reverses_the_question() {
        let shown =
            question_safe_text("a\nb\u{202E}c\u{2028}d\u{200B}e\u{FEFF}f\u{E0041}g\u{200D}h");
        assert_eq!(
            shown,
            "a\\u{A}b\\u{202E}c\\u{2028}d\\u{200B}e\\u{FEFF}f\\u{E0041}g\\u{200D}h"
        );
    }

    #[test]
    fn a_long_name_or_a_run_of_spaces_cannot_push_the_question_away() {
        let long = format!("start{}end", "x".repeat(40_000));
        let shown = question_safe_text(&long);
        assert!(shown.chars().count() < LONGEST_NAME + 60, "{}", shown.len());
        assert!(shown.starts_with("startx") && shown.ends_with("xend"));
        assert!(shown.contains("[... 39008 more characters ...]"), "{shown}");

        let spaced = question_safe_text(&format!("a{}b", " ".repeat(300)));
        assert_eq!(spaced, "a [300 spaces] b");

        // Both at once: still short, and still says what was left out.
        let both = question_safe_text(&format!("a{}b", " ".repeat(5_000)));
        assert!(both.chars().count() < 120, "{both}");
        assert!(both.contains("more characters"), "{both}");
        // A comment keeps more of its text than a name does.
        let body = "y".repeat(3_000);
        assert_eq!(question_safe_body(&body), body);
    }
}
