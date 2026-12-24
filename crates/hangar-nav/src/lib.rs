use hangar_core::{NavItem, QuickOpenResult};
use std::collections::HashMap;

/// Puts every item under its folder, each folder's by priority and then name. An item whose
/// folder isn't in the list is left out.
pub fn build_tree(mut items: Vec<NavItem>) -> Vec<NavItem> {
    items.sort_by_cached_key(|item| (item.priority, item.display_name.to_ascii_lowercase()));
    let mut roots = Vec::new();
    // Grouped once: looking through the tree for each item's folder takes minutes in a
    // project with a hundred thousand files.
    let mut by_parent = HashMap::<i64, Vec<NavItem>>::new();
    for mut item in items {
        item.children = Vec::new();
        match item.parent_nav_id {
            Some(parent) => by_parent.entry(parent).or_default().push(item),
            None => roots.push(item),
        }
    }
    attach_children(&mut roots, &mut by_parent);
    roots
}

fn attach_children(items: &mut [NavItem], by_parent: &mut HashMap<i64, Vec<NavItem>>) {
    for item in items {
        if let Some(children) = by_parent.remove(&item.id) {
            item.children = children;
            attach_children(&mut item.children, by_parent);
        }
    }
}

/// Reduces text to a search key: Unicode-aware lowercase with Latin diacritics
/// removed, so "LEÇON", "leçon" and "lecon" all fold to the same thing.
///
/// SQLite's `lower()` and Rust's `to_ascii_lowercase()` both stop at A-Z, which
/// is invisible until someone searches a name that is not English: typing the
/// word in capitals returned nothing at all, and typing it without its accents
/// returned nothing either. Combining marks are
/// dropped outright so a name stored decomposed (what macOS hands us) folds the
/// same as the composed spelling of the same word.
///
/// This lives here, next to the scorer, because the database stores the folded
/// key and the scorer re-derives it: two copies of these rules would drift, and
/// a row the query found but the scorer folded differently is dropped silently.
/// Pure ASCII folds exactly as `to_ascii_lowercase` did, so nothing English
/// changes.
pub fn fold_search_text(value: &str) -> String {
    let mut folded = String::with_capacity(value.len());
    for character in value.chars() {
        for lowered in character.to_lowercase() {
            if matches!(lowered, '\u{0300}'..='\u{036f}') {
                continue;
            }
            match latin_without_diacritic(lowered) {
                Some(plain) => folded.push_str(plain),
                None => folded.push(lowered),
            }
        }
    }
    folded
}

/// The lowercase Latin-1 Supplement and Latin Extended-A letters, each mapped to
/// the unaccented letters someone would type instead. Anything outside that
/// range (Greek, Cyrillic, CJK, emoji) is left exactly as it is.
fn latin_without_diacritic(character: char) -> Option<&'static str> {
    Some(match character {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ď' | 'đ' | 'ð' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĳ' => "ij",
        'ĵ' => "j",
        'ķ' | 'ĸ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' | 'ŉ' | 'ŋ' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ſ' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'þ' => "th",
        _ => return None,
    })
}

pub fn score_quick_open(label: &str, path: &str, query: &str) -> Option<i64> {
    let normalized_query = fold_search_text(query.trim());
    if normalized_query.is_empty() {
        return Some(1);
    }
    let label_lower = fold_search_text(label);
    let path_lower = fold_search_text(path);
    let label_stem = label_match_stem(&label_lower);
    let base_score = if label_lower == normalized_query || label_stem == normalized_query {
        Some(100)
    } else if label_lower.starts_with(&normalized_query) {
        Some(85)
    } else if label_lower.contains(&normalized_query) {
        Some(75)
    } else if path_lower.contains(&normalized_query) {
        Some(50)
    } else {
        fuzzy_contains(&path_lower, &normalized_query).then_some(25)
    }?;
    let score = base_score + quick_open_context_bonus(&path_lower)
        - quick_open_path_penalty(&path_lower)
        - quick_open_depth_penalty(&path_lower);
    Some(score.max(1))
}

pub fn score_quick_open_with_project(
    label: &str,
    path: &str,
    project_name: &str,
    project_path: &str,
    query: &str,
) -> Option<i64> {
    let normalized_query = fold_search_text(query.trim());
    if normalized_query.is_empty() {
        return Some(1);
    }
    let tokens = normalized_query.split_whitespace().collect::<Vec<_>>();
    if tokens.len() == 1 {
        return score_quick_open(label, path, query);
    }

    let label_lower = fold_search_text(label);
    let path_lower = fold_search_text(path);
    let project_name_lower = fold_search_text(project_name);
    let project_path_lower = fold_search_text(project_path);
    let matches_file = |token: &str| label_lower.contains(token) || path_lower.contains(token);
    let matches_context = |token: &str| {
        matches_file(token)
            || project_name_lower.contains(token)
            || project_path_lower.contains(token)
    };
    if !tokens.iter().all(|token| matches_context(token)) {
        return None;
    }

    let file_tokens = tokens
        .iter()
        .copied()
        .filter(|token| matches_file(token))
        .collect::<Vec<_>>();
    if file_tokens.is_empty() {
        return None;
    }
    let best_file_score = file_tokens
        .iter()
        .filter_map(|token| score_quick_open(label, path, token))
        .max()?;
    let additional_file_terms = file_tokens.len().saturating_sub(1) as i64;
    let project_terms = tokens.len().saturating_sub(file_tokens.len()) as i64;
    Some(best_file_score + additional_file_terms * 4 + project_terms * 8)
}

pub fn sort_quick_open(mut results: Vec<QuickOpenResult>) -> Vec<QuickOpenResult> {
    results.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then(fold_search_text(&left.label).cmp(&fold_search_text(&right.label)))
    });
    results
}

fn fuzzy_contains(value: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let mut chars = query.chars();
    let Some(mut needle) = chars.next() else {
        return true;
    };
    for ch in value.chars() {
        if ch == needle {
            if let Some(next) = chars.next() {
                needle = next;
            } else {
                return true;
            }
        }
    }
    false
}

fn label_match_stem(label_lower: &str) -> &str {
    [".markdown", ".md", ".mdx", ".txt"]
        .iter()
        .find_map(|suffix| label_lower.strip_suffix(suffix))
        .unwrap_or(label_lower)
}

fn quick_open_context_bonus(path_lower: &str) -> i64 {
    let file_name = path_segments(path_lower).last().copied().unwrap_or("");
    match file_name {
        "readme.md" | "readme" | "agents.md" | "claude.md" | "gemini.md" => 12,
        _ => 0,
    }
}

fn quick_open_depth_penalty(path_lower: &str) -> i64 {
    let depth = path_segments(path_lower).len().saturating_sub(1) as i64;
    (depth * 4).min(32)
}

fn quick_open_path_penalty(path_lower: &str) -> i64 {
    let segments = path_segments(path_lower);
    let has_segment = |needle: &str| segments.contains(&needle);
    if [
        ".git",
        ".ssh",
        "node_modules",
        ".venv",
        "venv",
        "env",
        "target",
        "dist",
        "build",
        ".cache",
        ".pytest_cache",
        ".mypy_cache",
        ".ruff_cache",
        ".hypothesis",
        ".tox",
        ".nox",
        ".turbo",
        ".vite",
        ".parcel-cache",
        ".next",
        ".nuxt",
        ".svelte-kit",
        ".browser-profile",
        "__pycache__",
        "site-packages",
    ]
    .iter()
    .any(|segment| has_segment(segment))
    {
        return 110;
    }
    if has_segment_sequence(&segments, &[".local", "cargo", "registry"])
        || [
            "third_party",
            "third-party",
            "vendor",
            "vendors",
            "external",
            "deps",
        ]
        .iter()
        .any(|segment| has_segment(segment))
    {
        return 70;
    }
    0
}

fn path_segments(path_lower: &str) -> Vec<&str> {
    path_lower
        .split(['/', '\\'])
        .filter(|segment| !segment.is_empty())
        .collect()
}

fn has_segment_sequence(segments: &[&str], needle: &[&str]) -> bool {
    !needle.is_empty()
        && segments
            .windows(needle.len())
            .any(|window| window == needle)
}

#[cfg(test)]
mod tree_tests {
    use super::*;

    fn item(id: i64, parent: Option<i64>, priority: i64, name: &str) -> NavItem {
        serde_json::from_value(serde_json::json!({
            "id": id, "projectId": 1, "nodeId": null, "parentNavId": parent, "path": name,
            "displayPath": name, "displayName": name, "itemKind": "file", "priority": priority,
            "isContext": false, "isMarkdown": false, "isSensitive": false, "protectedLevel": null,
            "childCount": 0, "fullyScanned": true, "collapseDefault": false, "scanError": null,
            "aggregateApparentBytes": null, "aggregateAllocatedBytes": null,
            "aggregatePhysicalBytes": null, "aggregateBytesPartial": false, "modifiedAt": null,
            "children": []
        }))
        .unwrap()
    }

    fn shape(items: &[NavItem]) -> String {
        items
            .iter()
            .map(|item| format!("{}({})", item.id, shape(&item.children)))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn a_tree_puts_every_item_under_its_folder_in_order() {
        // Children before their folder, letter case ignored, priority first; an item whose
        // folder isn't there (or is itself) isn't shown.
        let items = vec![
            item(5, Some(2), 1, "b"),
            item(6, Some(2), 1, "A"),
            item(7, Some(2), 0, "z"),
            item(2, Some(1), 1, "src"),
            item(1, None, 1, "root"),
            item(8, Some(99), 0, "lost"),
            item(9, Some(9), 0, "itself"),
            item(3, None, 0, "first"),
        ];
        assert_eq!(shape(&build_tree(items)), "3() 1(2(7() 6() 5()))");
        // A large project's tree is put together in milliseconds, not by looking through all of
        // it for each item.
        let many: Vec<_> = (1..=30_000)
            .map(|id| {
                item(
                    id,
                    (id > 1).then_some(id / 50 + 1).filter(|at| *at < id),
                    0,
                    "x",
                )
            })
            .collect();
        let started = std::time::Instant::now();
        assert!(!build_tree(many).is_empty());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_leaves_ascii_exactly_as_lowercasing_did() {
        // The overwhelming majority of names are ASCII, and none of them may
        // change meaning because folding replaced to_ascii_lowercase.
        for value in ["README.md", "Cargo.toml", "src/App.tsx", "HANGAR-2026", ""] {
            assert_eq!(fold_search_text(value), value.to_ascii_lowercase());
        }
    }

    #[test]
    fn folding_makes_one_word_out_of_its_spellings() {
        let expected = "lecon-nino";
        for spelling in ["leçon-niño", "LEÇON-NIÑO", "Leçon-Niño", "lecon-nino"] {
            assert_eq!(fold_search_text(spelling), expected, "{spelling:?}");
        }
        // The same name typed on a Mac, where the name arrives decomposed: a
        // plain "c" followed by a combining cedilla rather than "ç".
        assert_eq!(fold_search_text("lec\u{0327}on-nin\u{0303}o"), expected);
    }

    #[test]
    fn folding_expands_the_letters_that_stand_for_two() {
        assert_eq!(fold_search_text("Straße"), "strasse");
        assert_eq!(fold_search_text("Æther"), "aether");
        assert_eq!(fold_search_text("Œuvre"), "oeuvre");
    }

    #[test]
    fn folding_leaves_alphabets_it_does_not_understand_alone() {
        // Stripping marks is a Latin rule. Greek, Cyrillic, CJK and emoji must
        // survive untouched, or a name made of them stops matching itself.
        for value in ["Ελλάδα", "Привет", "日本語", "🔥"] {
            assert_eq!(fold_search_text(value), value.to_lowercase());
            assert!(!fold_search_text(value).is_empty());
        }
    }

    /// The frontend folds the same text for the sidebar and quick open. When the
    /// two disagree, a project passes one and scores zero in the other and simply
    /// vanishes, with nothing to show for it. The corpus is the contract; the
    /// frontend suite reads the same file.
    #[test]
    fn folds_every_shared_corpus_case_the_same_way() {
        let corpus: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/search/fold-corpus.json"
        )))
        .expect("the shared fold corpus must parse");
        let shared = corpus["shared"]
            .as_array()
            .expect("the corpus must carry a shared section");
        assert!(shared.len() >= 20, "the shared corpus was gutted");
        for case in shared {
            let input = case["input"].as_str().expect("every case needs an input");
            let expected = case["folded"].as_str().expect("every case needs a fold");
            assert_eq!(
                fold_search_text(input),
                expected,
                "{input:?} folded differently than the frontend will"
            );
        }
    }

    #[test]
    fn an_accented_name_scores_for_every_spelling_of_the_query() {
        for query in ["leçon", "LEÇON", "lecon"] {
            assert!(
                score_quick_open("Leçon.md", "docs/Leçon.md", query).is_some(),
                "typing {query:?} scored nothing"
            );
        }
    }

    #[test]
    fn scores_exact_above_path_match() {
        assert!(
            score_quick_open("README.md", "docs/README.md", "README.md").unwrap()
                > score_quick_open("other", "docs/README.md", "readme").unwrap()
        );
    }

    #[test]
    fn combines_file_and_project_terms_in_any_order() {
        let forward = score_quick_open_with_project(
            "README.md",
            "README.md",
            "CodeHangar",
            r"C:\Work\CodeHangar",
            "README CodeHangar",
        );
        let reverse = score_quick_open_with_project(
            "README.md",
            "README.md",
            "CodeHangar",
            r"C:\Work\CodeHangar",
            "CodeHangar README",
        );

        assert!(forward.is_some());
        assert_eq!(forward, reverse);
        assert!(score_quick_open_with_project(
            "README.md",
            "README.md",
            "AnotherProject",
            r"C:\Work\AnotherProject",
            "README CodeHangar",
        )
        .is_none());
        assert!(score_quick_open_with_project(
            "README.md",
            "README.md",
            "CodeHangar",
            r"C:\Work\CodeHangar",
            "CodeHangar",
        )
        .is_none());
    }

    #[test]
    fn dependency_readmes_rank_below_project_context() {
        let project_readme = QuickOpenResult {
            node_id: 1,
            project_id: 1,
            label: "README.md".to_string(),
            path: "README.md".to_string(),
            item_kind: "file".to_string(),
            score: score_quick_open("README.md", "README.md", "README").unwrap(),
        };
        let dependency_readme = QuickOpenResult {
            node_id: 2,
            project_id: 1,
            label: "README".to_string(),
            path: ".browser-profile/Default/README".to_string(),
            item_kind: "file".to_string(),
            score: score_quick_open("README", ".browser-profile/Default/README", "README").unwrap(),
        };

        assert!(project_readme.score > dependency_readme.score);
        let sorted = sort_quick_open(vec![dependency_readme, project_readme]);
        assert_eq!(sorted[0].path, "README.md");
    }

    #[test]
    fn nested_vendor_readmes_rank_below_root_markdown() {
        let root_readme = score_quick_open("README.md", "README.md", "README").unwrap();
        let vendor_readme =
            score_quick_open("README", "third_party/openvr/src/README", "README").unwrap();
        let nested_tool_readme = score_quick_open(
            "README-dev.md",
            "servers/llama.cpp/tools/server/README-dev.md",
            "README",
        )
        .unwrap();

        assert!(root_readme > vendor_readme);
        assert!(root_readme > nested_tool_readme);
    }

    #[test]
    fn generated_cache_readmes_rank_below_root_markdown() {
        let root_readme = score_quick_open("README.md", "README.md", "README").unwrap();
        for cache_dir in [
            ".pytest_cache",
            ".mypy_cache",
            ".ruff_cache",
            ".hypothesis",
            ".tox",
            ".nox",
            ".turbo",
            ".vite",
            ".parcel-cache",
            ".next",
            ".nuxt",
            ".svelte-kit",
        ] {
            let cache_readme =
                score_quick_open("README.md", &format!("{cache_dir}/README.md"), "README").unwrap();
            assert!(root_readme > cache_readme, "cache directory: {cache_dir}");
        }
    }
}
