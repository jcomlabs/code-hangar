//! Facts a careful person checks before deleting a folder or file, gathered on this PC for a
//! cleanup check's second opinion (deletion benchmark, 15 Oct 2026): which files outside it
//! mention its files by name (program code and settings, not only docs), an identical copy
//! next to it, what kind of files it holds, autosave copies of files that exist elsewhere, and
//! whether the project's build writes it. Files are read here, locally and without following
//! links; only names and counts go into the facts, never file contents.

use std::path::{Path, PathBuf};

use hangar_intelligence::EvidenceFact;

use crate::review_evidence::{bounded_label, fact};

/// Text files read when looking for mentions.
const MAX_SCANNED_FILES: usize = 3000;
/// A larger file isn't read for mentions.
const MAX_SCANNED_FILE_BYTES: u64 = 512 * 1024;
/// At most this much text is read in all.
const MAX_SCANNED_TOTAL_BYTES: u64 = 40 * 1024 * 1024;
/// At most this many of the target's own file names are looked for.
const MAX_TARGET_NAMES: usize = 200;
/// Files read when listing what the target holds.
const MAX_TARGET_ENTRIES: usize = 5000;

/// Extensions of files that name other files: code, settings, scripts, pages and docs.
const TEXT_EXTENSIONS: &[&str] = &[
    "js",
    "jsx",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "vue",
    "svelte",
    "astro",
    "py",
    "rs",
    "go",
    "java",
    "kt",
    "cs",
    "rb",
    "php",
    "swift",
    "c",
    "h",
    "cpp",
    "hpp",
    "sh",
    "ps1",
    "bat",
    "cmd",
    "yaml",
    "yml",
    "json",
    "toml",
    "ini",
    "cfg",
    "conf",
    "env.example",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "md",
    "mdx",
    "txt",
    "xml",
    "gradle",
    "make",
    "dockerfile",
    "tf",
    "tscn",
    "tres",
    "gd",
    "godot",
    "csproj",
    "fsproj",
    "props",
    "targets",
    "sln",
    "xaml",
    "razor",
    "cshtml",
    "mdc",
    "rst",
    "adoc",
    "tex",
    "lua",
    "r",
    "dart",
    "scala",
    "sql",
    "example",
];

/// File names too common to tell anything when another file mentions them.
const GENERIC_NAMES: &[&str] = &[
    "index",
    "main",
    "readme",
    "package",
    "__init__",
    "mod",
    "lib",
    "app",
    "config",
    "settings",
    "test",
    "tests",
    "setup",
    "license",
    "changelog",
    "makefile",
    "dockerfile",
];

/// Folders never read for mentions: dependency, environment, build and tool folders.
fn skipped_folder(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "node_modules"
            | ".git"
            | ".venv"
            | "venv"
            | "target"
            | "dist"
            | "build"
            | "_site"
            | ".next"
            | ".cache"
            | "__pycache__"
            | ".ipynb_checkpoints"
            | ".ssh"
    )
}

struct Entry {
    path: PathBuf,
    size: u64,
}

/// Files under `folder`, without following links, skipping tool folders; at most `limit`.
fn walk(folder: &Path, skip: Option<&Path>, limit: usize, out: &mut Vec<Entry>) -> bool {
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            if skip.is_some_and(|skip| path == skip) {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                let name = item.file_name().to_string_lossy().to_string();
                if !skipped_folder(&name) {
                    stack.push(path);
                }
            } else if meta.is_file() {
                if out.len() >= limit {
                    return false;
                }
                out.push(Entry {
                    path,
                    size: meta.len(),
                });
            }
        }
    }
    true
}

/// The target's own files, including inside tool folders (a target may be one).
fn target_files(target: &Path) -> (Vec<Entry>, bool) {
    let mut files = Vec::new();
    let mut stack = vec![target.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in read.flatten() {
            let path = item.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                if files.len() >= MAX_TARGET_ENTRIES {
                    return (files, false);
                }
                files.push(Entry {
                    path,
                    size: meta.len(),
                });
            }
        }
    }
    (files, true)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// A name worth looking for: not a generic one, and long enough to be specific.
fn distinctive(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    name.len() >= 5 && !GENERIC_NAMES.contains(&stem.as_str())
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Every fact this module adds for a cleanup check's target.
pub(crate) fn deletion_facts(root: &Path, target: &Path, is_directory: bool) -> Vec<EvidenceFact> {
    let mut facts = Vec::new();
    let (target_entries, target_complete) = if is_directory {
        target_files(target)
    } else {
        let size = std::fs::symlink_metadata(target)
            .map(|meta| meta.len())
            .unwrap_or(0);
        (
            vec![Entry {
                path: target.to_path_buf(),
                size,
            }],
            true,
        )
    };

    // A known tool's own folder or file, or a tool's settings people chose.
    facts.extend(known_tool_facts(target, is_directory));

    // What it holds, by kind.
    if !target_entries.is_empty() {
        facts.extend(kinds_fact(&target_entries, target_complete));
    }

    // Autosave copies of files that exist outside it.
    if is_directory {
        facts.extend(autosave_fact(target, &target_entries));
    }

    // The project's build writes it.
    if is_directory {
        facts.extend(build_output_fact(root, target));
    }

    // A package of a JavaScript workspace, or its dependency folder.
    if is_directory {
        facts.extend(workspace_fact(root, target));
    }

    // The rest of the project, for mentions and copies.
    let mut project = Vec::new();
    let complete_walk = walk(root, Some(target), MAX_SCANNED_FILES * 4, &mut project);

    // An identical copy next to it (a file only).
    if !is_directory {
        if let Some(entry) = target_entries.first() {
            facts.extend(copy_fact(root, entry, &project));
        }
    }

    // Files outside it that mention its files by name. Not for a dependency or build folder
    // (its file names are the tools', not the project's), and not a name a file outside it
    // also has: a mention of that name may mean the other file.
    if is_directory && skipped_folder(&file_name(target)) {
        return facts;
    }
    let outside_names: std::collections::HashSet<String> = project
        .iter()
        .map(|entry| file_name(&entry.path).to_ascii_lowercase())
        .collect();
    let names: Vec<String> = {
        let mut names: Vec<String> = target_entries
            .iter()
            .map(|entry| file_name(&entry.path))
            .filter(|name| distinctive(name) && !outside_names.contains(&name.to_ascii_lowercase()))
            .collect();
        names.sort();
        names.dedup();
        names.truncate(MAX_TARGET_NAMES);
        names
    };
    // For a file: the files next to it, to tell whether the project names its files at all.
    let siblings: Vec<String> = if is_directory {
        Vec::new()
    } else {
        let folder = target.parent();
        let mut siblings: Vec<String> = project
            .iter()
            .filter(|entry| entry.path.parent() == folder)
            .map(|entry| file_name(&entry.path))
            .filter(|name| distinctive(name))
            .collect();
        siblings.sort();
        siblings.truncate(MAX_TARGET_NAMES);
        siblings
    };
    // For a folder: its path in the project, when specific enough to tell (`migrations`,
    // `public/fonts`, `.cursor`; not `src` or `docs` alone).
    let folder_path = if is_directory {
        let path = relative(root, target).to_ascii_lowercase();
        let specific =
            path.contains('/') || (path.len() >= 4 && !GENERIC_FOLDERS.contains(&path.as_str()));
        (specific && !path.is_empty() && path != ".").then_some(path)
    } else {
        None
    };
    if !names.is_empty() || folder_path.is_some() {
        facts.push(mentions_fact(
            root,
            &project,
            &names,
            &siblings,
            folder_path.as_deref(),
            complete_walk,
        ));
    }
    facts
}

/// Text people read rather than programs: a mention there describes a file, it doesn't use it.
const DOCUMENT_EXTENSIONS: &[&str] = &["md", "mdx", "txt", "rst", "adoc", "tex"];

/// Folder names too common to tell anything when a file mentions them.
const GENERIC_FOLDERS: &[&str] = &[
    "src", "app", "lib", "docs", "data", "assets", "images", "public", "build", "dist", "test",
    "tests", "scripts", "config", "static", "content", "files", "source", "output", "temp",
];

/// `needle` appears in `text` as a whole name: not inside a longer name.
fn contains_name(text: &str, needle: &str) -> bool {
    let part = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    text.match_indices(needle).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + needle.len()..].chars().next();
        !before.is_some_and(part) && !after.is_some_and(part)
    })
}

/// A folder a known tool writes and recreates, recognised by its name AND a file of that tool
/// found next to it (or inside it) just now: (folder name, files that must be next to it, at
/// least one; a marker inside it instead when the list is empty; what recreates it).
const TOOL_OUTPUTS: &[(&str, &[&str], &[&str], &str)] = &[
    ("vendor", &["composer.json", "composer.lock"], &["composer/installed.json", "autoload.php"], "Composer installs the PHP packages listed in composer.json here; `composer install` puts them back"),
    ("vendor", &["go.mod"], &["modules.txt"], "Go copies the modules listed in go.mod here; `go mod vendor` puts them back"),
    (".tox", &["tox.ini", "pyproject.toml", "setup.cfg"], &[], "tox creates its test environments here and recreates them on its next run"),
    ("bin", &["*.csproj", "*.fsproj", "*.vbproj"], &[], "the .NET build writes its compiled output here; building the project recreates it"),
    ("obj", &["*.csproj", "*.fsproj", "*.vbproj"], &[], "the .NET build writes its intermediate files here; building the project recreates it"),
    (".vs", &["*.sln"], &[], "Visual Studio keeps its local per-user cache for the solution here (window layout, code index); it recreates it when the solution opens"),
    ("build", &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"], &[], "Gradle writes its build output here; building the project recreates it"),
    (".gradle", &["build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts"], &[], "Gradle keeps its local cache for the project here and recreates it on the next build"),
    (".godot", &["project.godot"], &[], "the Godot editor keeps its import cache here and re-imports the project's files when it opens"),
    (".pytest_cache", &[], &["CACHEDIR.TAG"], "pytest keeps its cache here and recreates it on the next test run"),
    (".mypy_cache", &[], &["CACHEDIR.TAG"], "mypy keeps its cache here and recreates it on the next type check"),
    (".ruff_cache", &[], &["CACHEDIR.TAG"], "Ruff keeps its cache here and recreates it on the next check"),
    ("htmlcov", &[], &["index.html"], "coverage.py writes its HTML report here; the next coverage run recreates it"),
    ("coverage", &["package.json"], &["lcov.info"], "the test runner writes its coverage report here; the next coverage run recreates it"),
    (".turbo", &["package.json"], &[], "Turborepo keeps its local cache here and recreates it"),
    (".parcel-cache", &["package.json"], &[], "Parcel keeps its cache here and recreates it"),
    (".svelte-kit", &["package.json"], &[], "SvelteKit writes its generated files here and recreates them"),
    (".nuxt", &["package.json"], &[], "Nuxt writes its generated files here and recreates them"),
    (".angular", &["angular.json"], &[], "the Angular CLI keeps its cache here and recreates it"),
    ("storybook-static", &["package.json"], &["index.html"], "`storybook build` writes the static Storybook here; running it again recreates it"),
    ("site", &["mkdocs.yml"], &[], "`mkdocs build` writes the built site here; running it again recreates it"),
    (".aider.tags.cache.v3", &[], &["cache.db"], "aider keeps its map of the repository's code here and rebuilds it automatically"),
];

/// Files a known program writes and recreates by itself.
const TOOL_FILES: &[(&str, &str)] = &[
    ("thumbs.db", "Windows writes Thumbs.db to cache the folder's thumbnails and recreates it when the folder is viewed"),
    ("desktop.ini", "Windows keeps the folder's display settings in desktop.ini"),
    (".ds_store", "macOS writes .DS_Store to remember the folder's view settings and recreates it"),
];

/// Settings people choose, kept by a known tool: nothing recreates the person's choices.
const PEOPLE_CONFIG: &[(&str, &str)] = &[
    (".obsidian", "Obsidian keeps this vault's settings and installed plugins here: the person's choices, which Obsidian doesn't recreate"),
    (".cursor", "Cursor keeps this project's rules here: instructions people wrote for the AI, which nothing recreates"),
    (".claude", "Claude Code keeps this project's settings and permissions here: choices people made, which nothing recreates"),
    (".vscode", "VS Code keeps this project's shared settings here: choices people made, which nothing recreates"),
    (".github", "GitHub reads this project's workflows and settings from here: files people wrote, which nothing recreates"),
    ("agents.md", "AI coding tools read this file as the project's instructions: text people wrote, which nothing recreates"),
    ("claude.md", "Claude Code reads this file as the project's instructions: text people wrote, which nothing recreates"),
    ("gemini.md", "Antigravity and Gemini CLI read this file as the project's instructions: text people wrote, which nothing recreates"),
    (".cursorrules", "Cursor reads this file as the project's rules: text people wrote, which nothing recreates"),
];

/// A file named `pattern` (or `*.ext`) is in `folder`, checked just now without following links.
fn has_file(folder: &Path, pattern: &str) -> bool {
    match pattern.strip_prefix('*') {
        Some(ext) => std::fs::read_dir(folder).is_ok_and(|read| {
            read.flatten().any(|item| {
                item.file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with(ext)
                    && item.file_type().is_ok_and(|kind| kind.is_file())
            })
        }),
        None => std::fs::symlink_metadata(folder.join(pattern)).is_ok_and(|meta| meta.is_file()),
    }
}

/// What a careful person knows about a folder or file a known tool writes, or a tool's
/// settings people chose, each confirmed by the tool's own files on disk, not by the name alone.
fn known_tool_facts(target: &Path, is_directory: bool) -> Vec<EvidenceFact> {
    let mut facts = Vec::new();
    let name = file_name(target).to_ascii_lowercase();
    let Some(holder) = target.parent() else {
        return facts;
    };
    if is_directory {
        for (folder, next_to, inside, text) in TOOL_OUTPUTS {
            if name != *folder {
                continue;
            }
            let beside = next_to.iter().find(|file| has_file(holder, file));
            let marker = inside.iter().find(|file| has_file(target, file));
            let confirmed = match (next_to.is_empty(), inside.is_empty()) {
                (true, true) => true,
                (true, false) => marker.is_some(),
                (false, true) => beside.is_some(),
                (false, false) => beside.is_some() && marker.is_some(),
            };
            if !confirmed {
                continue;
            }
            let found: Vec<&str> = beside.into_iter().chain(marker).copied().collect();
            facts.push(fact(
                "tool-output",
                "files next to it and inside it, checked just now (fixed names only)",
                format!(
                    "A tool's own folder: {text}{}. Code that uses it works again once the tool puts it back.",
                    if found.is_empty() {
                        String::new()
                    } else {
                        format!(" (found: {})", found.join(", "))
                    }
                ),
            ));
            break;
        }
        // The standard tag a program writes to mark a folder as a cache it recreates.
        if facts.is_empty() && has_file(target, "CACHEDIR.TAG") {
            let signed = hangar_fs::read_local_text_no_recall(&target.join("CACHEDIR.TAG"), 4096)
                .is_ok_and(|text| text.starts_with("Signature: 8a477f597d28d172789f06886806bc55"));
            if signed {
                facts.push(fact(
                    "tool-output",
                    "a file inside it, checked just now (fixed name and its standard first line only)",
                    "It holds CACHEDIR.TAG with the standard signature, the tag a program writes to mark a folder as a cache it can recreate.".to_string(),
                ));
            }
        }
    } else if let Some((_, text)) = TOOL_FILES.iter().find(|(file, _)| name == *file) {
        facts.push(fact(
            "tool-output",
            "its name, a fixed file name a known program writes",
            format!("{text}."),
        ));
    }
    if let Some((_, text)) = PEOPLE_CONFIG.iter().find(|(config, _)| name == *config) {
        let exists = if is_directory {
            std::fs::read_dir(target).is_ok_and(|mut read| read.next().is_some())
        } else {
            true
        };
        if exists {
            facts.push(fact(
                "people-settings",
                "its fixed name, a known tool's settings (contents not read)",
                format!("{text}."),
            ));
        }
    }
    facts
}

fn kinds_fact(entries: &[Entry], complete: bool) -> Option<EvidenceFact> {
    let mut counts: Vec<(String, u64)> = Vec::new();
    for entry in entries {
        let ext = extension(&entry.path);
        let ext = if ext.is_empty() {
            "(none)".to_string()
        } else {
            format!(".{ext}")
        };
        match counts.iter_mut().find(|(known, _)| *known == ext) {
            Some((_, count)) => *count += 1,
            None => counts.push((ext, 1)),
        }
    }
    counts.sort_by_key(|count| std::cmp::Reverse(count.1));
    let described = |ext: &str| match ext {
        ".pyc" | ".pyo" => " (compiled Python, written by Python from the source)",
        ".class" => " (compiled Java)",
        ".o" | ".obj" => " (compiler object files)",
        ".map" => " (source maps written by a build)",
        ".log" => " (logs)",
        ".tmp" | ".temp" => " (temporary files)",
        ".rlib" | ".rmeta" | ".d" => " (Rust build files)",
        ".jpg" | ".jpeg" | ".heic" | ".raw" | ".cr2" | ".nef" | ".dng" => " (photos)",
        ".mov" | ".mp4" | ".mkv" | ".avi" | ".mxf" => " (videos)",
        ".wav" | ".mp3" | ".flac" => " (audio)",
        ".md" | ".txt" => " (text people write: notes or docs)",
        ".sql" => " (SQL: a schema, queries or a database dump)",
        ".db" | ".sqlite" | ".sqlite3" => " (databases: data)",
        ".psd" | ".kra" | ".blend" | ".fig" | ".sketch" | ".xcf" => {
            " (design or art files people make)"
        }
        ".docx" | ".xlsx" | ".pptx" | ".pdf" | ".odt" => " (documents)",
        ".dll" | ".exe" | ".pdb" => " (compiled programs)",
        _ => "",
    };
    let parts: Vec<String> = counts
        .iter()
        .take(5)
        .map(|(ext, count)| format!("{count} {ext}{}", described(ext)))
        .collect();
    Some(fact(
        "file-kinds",
        "files inside it, checked just now (names only)",
        format!(
            "Its files by kind: {}{}{}.",
            parts.join(", "),
            if counts.len() > 5 { ", and others" } else { "" },
            if complete {
                ""
            } else {
                " (not every file was counted)"
            }
        ),
    ))
}

fn autosave_fact(target: &Path, entries: &[Entry]) -> Option<EvidenceFact> {
    let parent = target.parent()?;
    let mut copies = Vec::new();
    for entry in entries {
        let name = file_name(&entry.path);
        let Some((stem, ext)) = name.rsplit_once('.') else {
            continue;
        };
        let Some(original) = stem.strip_suffix("-checkpoint") else {
            continue;
        };
        let original_name = format!("{original}.{ext}");
        if std::fs::symlink_metadata(parent.join(&original_name)).is_ok_and(|meta| meta.is_file()) {
            copies.push(original_name);
        }
    }
    if copies.is_empty() {
        return None;
    }
    let all = copies.len() == entries.len();
    Some(fact(
        "autosave-copies",
        "file names inside it and next to it, checked just now",
        format!(
            "{} of its {} files {} automatic save {} of {} that {} next to it ({}).",
            copies.len(),
            entries.len(),
            if copies.len() == 1 { "is an" } else { "are" },
            if copies.len() == 1 { "copy" } else { "copies" },
            if copies.len() == 1 { "a file" } else { "files" },
            if copies.len() == 1 { "exists" } else { "exist" },
            copies
                .iter()
                .take(5)
                .map(|name| bounded_label(name))
                .collect::<Vec<_>>()
                .join(", ")
        ) + if all {
            " Every file it holds is such a copy."
        } else {
            ""
        },
    ))
}

fn build_output_fact(root: &Path, target: &Path) -> Option<EvidenceFact> {
    let folder = file_name(target).to_ascii_lowercase();
    // A build tool named in a build script, and the folder it writes by default.
    const TOOLS: &[(&str, &str)] = &[
        ("eleventy", "_site"),
        ("@11ty", "_site"),
        ("jekyll", "_site"),
        ("vite", "dist"),
        ("webpack", "dist"),
        ("parcel", "dist"),
        ("rollup", "dist"),
        ("astro", "dist"),
        ("next", ".next"),
        ("gatsby", "public"),
        ("hugo", "public"),
        ("nuxt", ".nuxt"),
        ("svelte-kit", ".svelte-kit"),
    ];
    let holder = target.parent()?;
    for folder_with_manifest in [holder, root] {
        let manifest = folder_with_manifest.join("package.json");
        let Ok(text) = hangar_fs::read_local_text_no_recall(&manifest, 256 * 1024) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(scripts) = value.get("scripts").and_then(|scripts| scripts.as_object()) else {
            continue;
        };
        for (script, command) in scripts {
            let command = command.as_str().unwrap_or_default().to_ascii_lowercase();
            if !script.contains("build") {
                continue;
            }
            for (tool, output) in TOOLS {
                if command.contains(tool) && folder == *output {
                    return Some(fact(
                        "build-output",
                        "the project's package.json build script, read just now (tool name only)",
                        format!(
                            "The project's build script runs {tool}, which writes its output to a folder with this name by default: running the build recreates it."
                        ),
                    ));
                }
            }
        }
    }
    None
}

/// The workspace patterns a package.json declares (`"workspaces": [..]` or `{"packages": [..]}`).
fn workspace_patterns(manifest: &Path) -> Option<Vec<String>> {
    let text = hangar_fs::read_local_text_no_recall(manifest, 256 * 1024).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let list = value.get("workspaces")?;
    let list = list.get("packages").unwrap_or(list).as_array()?;
    Some(
        list.iter()
            .filter_map(|item| item.as_str())
            .map(|item| item.trim_end_matches('/').replace('\\', "/"))
            .collect(),
    )
}

/// A path relative to the workspace root matches a pattern: exact, or `dir/*`.
fn in_workspace(relative: &str, patterns: &[String]) -> bool {
    patterns
        .iter()
        .any(|pattern| match pattern.strip_suffix("/*") {
            Some(dir) => relative
                .rsplit_once('/')
                .is_some_and(|(parent, _)| parent.eq_ignore_ascii_case(dir)),
            None => relative.eq_ignore_ascii_case(pattern),
        })
}

fn workspace_fact(root: &Path, target: &Path) -> Option<EvidenceFact> {
    let is_dependencies = file_name(target).eq_ignore_ascii_case("node_modules");
    let package = if is_dependencies {
        target.parent()?
    } else {
        target
    };
    if std::fs::symlink_metadata(package.join("package.json")).map_or(true, |meta| !meta.is_file())
    {
        return None;
    }
    let mut holder = package.parent();
    while let Some(folder) = holder {
        if !folder.starts_with(root) {
            break;
        }
        let manifest = folder.join("package.json");
        if let Some(patterns) = workspace_patterns(&manifest) {
            let relative = relative(folder, package);
            if !in_workspace(&relative, &patterns) {
                return None;
            }
            let lockfiles: Vec<&str> = [
                "package-lock.json",
                "yarn.lock",
                "pnpm-lock.yaml",
                "bun.lockb",
            ]
            .into_iter()
            .filter(|name| {
                std::fs::symlink_metadata(folder.join(name)).is_ok_and(|meta| meta.is_file())
            })
            .collect();
            let workspace = bounded_label(&self::relative(root, &manifest));
            let text = if is_dependencies {
                format!(
                    "Its folder is a package of the workspace declared in {workspace}, and that package's package.json lists what goes in it: installing the workspace's packages reinstalls it{}.",
                    if lockfiles.is_empty() {
                        " (no lockfile at the workspace root, so newer versions within the listed ranges may be installed)".to_string()
                    } else {
                        format!(" at the versions locked in {}", lockfiles.join(" and "))
                    }
                )
            } else {
                format!(
                    "It is a package of the workspace declared in {workspace} (it holds its own package.json): the workspace builds and installs it with its other packages."
                )
            };
            return Some(fact(
                "workspace",
                "package.json files above it, read just now (names and patterns only)",
                text,
            ));
        }
        if folder == root {
            break;
        }
        holder = folder.parent();
    }
    None
}

fn copy_fact(root: &Path, target: &Entry, project: &[Entry]) -> Option<EvidenceFact> {
    if target.size == 0 {
        return None;
    }
    let same_size: Vec<&Entry> = project
        .iter()
        .filter(|entry| entry.size == target.size && entry.path != target.path)
        .take(10)
        .collect();
    if same_size.is_empty() {
        return None;
    }
    let hash = |path: &Path| -> Option<blake3::Hash> {
        let mut file = hangar_fs::open_local_file_pinned_no_recall(path).ok()?;
        let mut hasher = blake3::Hasher::new();
        std::io::copy(&mut file, &mut hasher).ok()?;
        Some(hasher.finalize())
    };
    let own = hash(&target.path)?;
    let copies: Vec<String> = same_size
        .into_iter()
        .filter(|entry| hash(&entry.path) == Some(own))
        .map(|entry| bounded_label(&relative(root, &entry.path)))
        .collect();
    if copies.is_empty() {
        return None;
    }
    Some(fact(
        "identical-copy",
        "file contents compared byte for byte just now (names only)",
        format!(
            "An identical copy (same size and same contents) exists elsewhere in the project: {}. Deleting this one keeps that copy.",
            copies.join(", ")
        ),
    ))
}

fn mentions_fact(
    root: &Path,
    project: &[Entry],
    names: &[String],
    siblings: &[String],
    folder_path: Option<&str>,
    complete_walk: bool,
) -> EvidenceFact {
    // (how many, the first few) of code or settings files, and of documents, that name it.
    let mut users: (usize, Vec<String>) = (0, Vec::new());
    let mut documents: (usize, Vec<String>) = (0, Vec::new());
    let lower_names: Vec<String> = names.iter().map(|name| name.to_ascii_lowercase()).collect();
    let lower_siblings: Vec<String> = siblings
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut sibling_found: Option<String> = None;
    let mut scanned = 0usize;
    let mut total = 0u64;
    let mut complete = complete_walk;
    for entry in project {
        let ext = extension(&entry.path);
        let name = file_name(&entry.path).to_ascii_lowercase();
        if !TEXT_EXTENSIONS.contains(&ext.as_str()) && name != "dockerfile" && name != "makefile" {
            continue;
        }
        let path_text = entry.path.to_string_lossy();
        if hangar_protect::is_sensitive_path(&path_text)
            || hangar_protect::protected_level_for_path(&path_text).is_some()
        {
            continue;
        }
        if entry.size > MAX_SCANNED_FILE_BYTES {
            continue;
        }
        if scanned >= MAX_SCANNED_FILES || total + entry.size > MAX_SCANNED_TOTAL_BYTES {
            complete = false;
            break;
        }
        let Ok(text) = hangar_fs::read_local_text_no_recall(&entry.path, MAX_SCANNED_FILE_BYTES)
        else {
            continue;
        };
        scanned += 1;
        total += entry.size;
        let text = text.to_ascii_lowercase();
        if sibling_found.is_none() {
            if let Some(index) = lower_siblings
                .iter()
                .position(|wanted| text.contains(wanted.as_str()))
            {
                sibling_found = Some(format!(
                    "{} in {}",
                    bounded_label(&siblings[index]),
                    bounded_label(&relative(root, &entry.path))
                ));
            }
        }
        let referrer = bounded_label(&relative(root, &entry.path));
        let is_document = DOCUMENT_EXTENSIONS.contains(&ext.as_str());
        // A file it holds, named, is the more specific mention; else the folder's path.
        let named = lower_names
            .iter()
            .position(|wanted| text.contains(wanted.as_str()))
            .map(|index| bounded_label(&names[index]))
            .or_else(|| {
                folder_path
                    .filter(|path| contains_name(&text, path))
                    .map(|path| format!("the folder {}", bounded_label(path)))
            });
        if let Some(named) = named {
            let list = if is_document {
                &mut documents
            } else {
                &mut users
            };
            list.0 += 1;
            if list.1.len() < 6 {
                list.1.push(format!("{referrer} names {named}"));
            }
        }
    }
    let more = |list: &(usize, Vec<String>)| {
        if list.0 > list.1.len() {
            format!(" and {} more", list.0 - list.1.len())
        } else {
            String::new()
        }
    };
    let text = if users.0 == 0 && documents.0 == 0 {
        format!(
            "No file outside it in the project mentions {} (Code Hangar read {scanned} text files outside it: code, settings, scripts and docs){}.",
            match (names.len(), folder_path) {
                (0, _) => "its folder path".to_string(),
                (1, None) => "its name".to_string(),
                (count, None) => format!("any of its {count} distinctive file names"),
                (count, Some(_)) => format!("its folder path or any of its {count} distinctive file names"),
            },
            if complete { "" } else { "; not every file could be read" }
        ) + &match sibling_found {
            Some(sibling) => format!(
                " A file next to it is mentioned by name ({sibling}), so the project names the files it uses; this one is named nowhere."
            ),
            None => String::new(),
        }
    } else {
        let mut text = String::new();
        if users.0 > 0 {
            text.push_str(&format!(
                "Code or settings outside it name it, so they may read it or write to it: {}{}.",
                users.1.join("; "),
                more(&users)
            ));
        }
        if documents.0 > 0 {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!(
                "Documents outside it mention it (a document describes it; it doesn't use it): {}{}.",
                documents.1.join("; "),
                more(&documents)
            ));
            if users.0 == 0 {
                text.push_str(" No code or settings file names it.");
            }
        }
        text
    };
    fact(
        "mentioned-by",
        "text files of the project read on this PC just now (only names are sent)",
        text,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn text_of(facts: &[EvidenceFact], id: &str) -> Option<String> {
        facts
            .iter()
            .find(|fact| fact.id == id)
            .map(|fact| fact.text.clone())
    }

    #[test]
    fn a_file_named_in_code_is_reported_by_the_referrer_name_only() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("public/images/hero-photo.png"), "png");
        write(
            &root.join("src/App.jsx"),
            "import hero from '../public/images/hero-photo.png'; const secret = 1;",
        );
        let facts = deletion_facts(root, &root.join("public/images"), true);
        let text = text_of(&facts, "mentioned-by").unwrap();
        assert!(text.contains("src/App.jsx names hero-photo.png"), "{text}");
        assert!(
            !text.contains("secret"),
            "file contents never go into a fact: {text}"
        );
    }

    #[test]
    fn an_unmentioned_file_says_how_many_files_were_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("assets/old-banner.png"), "png");
        write(&root.join("src/main.js"), "console.log('hi')");
        write(&root.join("README.md"), "# readme");
        let facts = deletion_facts(root, &root.join("assets/old-banner.png"), false);
        let text = text_of(&facts, "mentioned-by").unwrap();
        assert!(text.starts_with("No file outside it"), "{text}");
        assert!(text.contains("read 2 text files"), "{text}");
        assert!(!text.contains("next to it"), "{text}");
        // A used file next to it says the project names the files it uses.
        write(&root.join("assets/logo-main.png"), "logo");
        write(
            &root.join("src/main.js"),
            "import logo from '../assets/logo-main.png';",
        );
        let facts = deletion_facts(root, &root.join("assets/old-banner.png"), false);
        let text = text_of(&facts, "mentioned-by").unwrap();
        assert!(text.contains("(logo-main.png in src/main.js)"), "{text}");
    }

    #[test]
    fn a_file_naming_the_folder_itself_is_reported() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("migrations/versions/0001_init.py"), "x");
        write(
            &root.join("alembic.ini"),
            "[alembic]\nscript_location = migrations\n",
        );
        let text = text_of(
            &deletion_facts(root, &root.join("migrations"), true),
            "mentioned-by",
        )
        .unwrap();
        assert!(
            text.contains("alembic.ini names the folder migrations"),
            "{text}"
        );
        // A longer name that contains it is not a mention.
        write(
            &root.join("alembic.ini"),
            "script_location = old_migrations_v1\n",
        );
        let text = text_of(
            &deletion_facts(root, &root.join("migrations"), true),
            "mentioned-by",
        )
        .unwrap();
        assert!(text.starts_with("No file outside it"), "{text}");
        // A generic folder name alone is not looked for.
        write(&root.join("src/x_unique.rs"), "x");
        write(&root.join("README.md"), "see src for the code");
        let text = text_of(
            &deletion_facts(root, &root.join("src"), true),
            "mentioned-by",
        )
        .unwrap();
        assert!(!text.contains("names the folder"), "{text}");
    }

    #[test]
    fn a_tool_folder_needs_the_tools_own_files_not_just_its_name() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("site/vendor/lib/a.php"), "x");
        // Named vendor, but no composer.json next to it: nothing is claimed.
        assert!(text_of(
            &deletion_facts(root, &root.join("site/vendor"), true),
            "tool-output"
        )
        .is_none());
        write(&root.join("site/composer.json"), "{}");
        write(&root.join("site/vendor/autoload.php"), "x");
        let text = text_of(
            &deletion_facts(root, &root.join("site/vendor"), true),
            "tool-output",
        )
        .unwrap();
        assert!(
            text.contains("composer install") && text.contains("composer.json"),
            "{text}"
        );
        write(&root.join("svc/App.csproj"), "<Project/>");
        write(&root.join("svc/bin/App.dll"), "MZ");
        assert!(text_of(
            &deletion_facts(root, &root.join("svc/bin"), true),
            "tool-output"
        )
        .is_some());
        // Any folder holding the standard cache tag.
        write(
            &root.join("x/cachey/CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55",
        );
        assert!(text_of(
            &deletion_facts(root, &root.join("x/cachey"), true),
            "tool-output"
        )
        .is_some());
        write(&root.join("x/fake/CACHEDIR.TAG"), "not the signature");
        assert!(text_of(
            &deletion_facts(root, &root.join("x/fake"), true),
            "tool-output"
        )
        .is_none());
    }

    #[test]
    fn settings_people_chose_and_their_own_files_are_named() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("vault/.obsidian/app.json"), "{}");
        let facts = deletion_facts(root, &root.join("vault/.obsidian"), true);
        assert!(text_of(&facts, "people-settings")
            .unwrap()
            .contains("Obsidian"));
        write(&root.join("photos/IMG_1.JPG"), "jpg");
        let facts = deletion_facts(root, &root.join("photos"), true);
        assert!(text_of(&facts, "file-kinds").unwrap().contains("(photos)"));
        write(&root.join("photos/Thumbs.db"), "cache");
        let facts = deletion_facts(root, &root.join("photos/Thumbs.db"), false);
        assert!(text_of(&facts, "tool-output")
            .unwrap()
            .contains("thumbnails"));
    }

    #[test]
    fn a_document_mentioning_it_is_told_apart_from_code_using_it() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("exports/web-small/pic-001.jpg"), "jpg");
        write(
            &root.join("README.txt"),
            "resized copies are in exports/web-small",
        );
        let text = text_of(
            &deletion_facts(root, &root.join("exports/web-small"), true),
            "mentioned-by",
        )
        .unwrap();
        assert!(
            text.starts_with("Documents outside it mention it"),
            "{text}"
        );
        assert!(
            text.contains("No code or settings file names it."),
            "{text}"
        );
        write(&root.join("publish.py"), "SRC = 'exports/web-small'");
        let text = text_of(
            &deletion_facts(root, &root.join("exports/web-small"), true),
            "mentioned-by",
        )
        .unwrap();
        assert!(
            text.starts_with("Code or settings outside it name it"),
            "{text}"
        );
        assert!(
            text.contains("publish.py names the folder exports/web-small"),
            "{text}"
        );
    }

    #[test]
    fn a_name_another_file_also_has_is_not_counted_as_a_mention() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("old/tsconfig.json"), "{}");
        write(&root.join("tsconfig.json"), "{}");
        write(
            &root.join("package.json"),
            "{\"scripts\":{\"build\":\"tsc -p tsconfig.json\"}}",
        );
        let facts = deletion_facts(root, &root.join("old"), true);
        assert!(text_of(&facts, "mentioned-by").is_none());
    }

    #[test]
    fn a_private_file_is_never_read_for_mentions() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("assets/team-logo.svg"), "svg");
        write(&root.join(".env"), "LOGO=team-logo.svg");
        let facts = deletion_facts(root, &root.join("assets/team-logo.svg"), false);
        let text = text_of(&facts, "mentioned-by").unwrap();
        assert!(text.starts_with("No file outside it"), "{text}");
    }

    #[test]
    fn an_identical_copy_is_found_by_contents_not_by_name() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("docs/product-spec.pdf"), "same bytes");
        write(&root.join("docs/product-spec (1).pdf"), "same bytes");
        write(&root.join("docs/other.pdf"), "different!");
        let facts = deletion_facts(root, &root.join("docs/product-spec (1).pdf"), false);
        let text = text_of(&facts, "identical-copy").unwrap();
        assert!(text.contains("docs/product-spec.pdf"), "{text}");
        assert!(!text.contains("other.pdf"), "{text}");
    }

    #[test]
    fn compiled_python_and_autosave_copies_are_named() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(&root.join("app/__pycache__/util.cpython-311.pyc"), "x");
        let facts = deletion_facts(root, &root.join("app/__pycache__"), true);
        assert!(text_of(&facts, "file-kinds")
            .unwrap()
            .contains("1 .pyc (compiled Python"));

        write(&root.join("nb/analysis.ipynb"), "{}");
        write(
            &root.join("nb/.ipynb_checkpoints/analysis-checkpoint.ipynb"),
            "{}",
        );
        let facts = deletion_facts(root, &root.join("nb/.ipynb_checkpoints"), true);
        let text = text_of(&facts, "autosave-copies").unwrap();
        assert!(
            text.contains("analysis.ipynb") && text.contains("Every file"),
            "{text}"
        );
    }

    #[test]
    fn a_workspace_package_and_its_dependencies_are_named() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(
            &root.join("package.json"),
            "{\"workspaces\":[\"packages/*\"]}",
        );
        write(
            &root.join("packages/web/package.json"),
            "{\"name\":\"web\"}",
        );
        write(&root.join("packages/web/node_modules/react/index.js"), "1");
        let deps = deletion_facts(root, &root.join("packages/web/node_modules"), true);
        let text = text_of(&deps, "workspace").unwrap();
        assert!(text.contains("reinstalls it (no lockfile"), "{text}");
        write(&root.join("package-lock.json"), "{}");
        let deps = deletion_facts(root, &root.join("packages/web/node_modules"), true);
        assert!(text_of(&deps, "workspace")
            .unwrap()
            .contains("locked in package-lock.json"));
        let package = deletion_facts(root, &root.join("packages/web"), true);
        assert!(text_of(&package, "workspace")
            .unwrap()
            .starts_with("It is a package of the workspace"));
        // A folder outside the workspace patterns gets no such fact.
        write(&root.join("tools/x/package.json"), "{}");
        assert!(text_of(
            &deletion_facts(root, &root.join("tools/x"), true),
            "workspace"
        )
        .is_none());
    }

    #[test]
    fn a_build_script_names_the_folder_it_writes() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write(
            &root.join("blog/package.json"),
            "{\"scripts\":{\"build\":\"npx @11ty/eleventy\"}}",
        );
        write(&root.join("blog/_site/index.html"), "<html>");
        let facts = deletion_facts(root, &root.join("blog/_site"), true);
        assert!(text_of(&facts, "build-output")
            .unwrap()
            .contains("runs eleventy"));
        // A folder the build doesn't write gets no such fact.
        write(&root.join("blog/notes/a.md"), "a");
        assert!(text_of(
            &deletion_facts(root, &root.join("blog/notes"), true),
            "build-output"
        )
        .is_none());
    }
}
