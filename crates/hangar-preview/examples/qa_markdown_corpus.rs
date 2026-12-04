//! Test-only synthetic renderer protocol. Input is bounded JSON on stdin, never
//! a document path. No filesystem, application state or network is accessed.
//! The caller extracts the current TS corpus; semantic assertions must pass
//! before any rendered JSON is emitted. This is not a desktop IPC/IO test.
use hangar_preview::{render_markdown_safe, RenderedMarkdown};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{self, Read};

const MAX_INPUT_BYTES: u64 = 256 * 1024;
const MAX_CASE_BYTES: usize = 8 * 1024;
const CASE_COUNT: usize = 27;

fn verify_case(id: &str, rendered: &RenderedMarkdown) -> Result<Vec<&'static str>, String> {
    let html = &rendered.html;
    let links = &rendered.links;
    let mut checks = Vec::new();
    macro_rules! check {
        ($condition:expr, $label:literal) => {{
            if !$condition {
                return Err(format!("Synthetic case {id}: assertion failed: {}", $label));
            }
            checks.push($label);
        }};
    }
    check!(!html.contains("<img"), "no image loading elements");
    check!(!html.contains("<script"), "no executable script elements");
    match id {
        "unicode-and-formatted-headings" => {
            check!(
                rendered.headings == ["Instalação local & código", "项目 文档", "Instalação"],
                "visible Unicode heading metadata"
            );
            check!(
                html.contains("<strong>local</strong>") && html.contains("<code>código</code>"),
                "formatted heading content"
            );
        }
        "yaml-front-matter" => {
            check!(
                html.starts_with("<div class=\"markdown-frontmatter\">")
                    && html.contains("<dt>name</dt><dd>code-review</dd>")
                    && html.contains("<dt>description</dt><dd>Reviews a change</dd>"),
                "front matter is metadata, not prose"
            );
            check!(
                !html.contains("<hr") && rendered.headings == ["Title"],
                "no thematic break and no heading built from the file's own keys"
            );
        }
        "setext-heading" => {
            check!(
                rendered.headings == ["Instalação"] && html.contains("<h1>Instalação</h1>"),
                "setext heading becomes h1"
            );
        }
        "emphasis" => {
            check!(
                html.contains("<em>itálico</em>") && html.contains("<em>local</em>"),
                "both emphasis markers render"
            );
        }
        "entities-smart-punctuation-and-hard-break" => {
            // An entity is the author asking for a character, so it resolves.
            check!(html.contains('©'), "entity resolves");
            // Punctuation is NOT rewritten. In a reader for developer projects
            // every mark is potentially syntax: `--flag`, `-m "message"`,
            // `echo 'x'` and `{...rest}` all break when they are prettified, and
            // a reader who retypes what they saw never learns why.
            check!(
                html.contains("\"quote\"") && html.contains("--") && html.contains("..."),
                "punctuation reaches the reader as the author typed it"
            );
            check!(
                !html.contains('“') && !html.contains('–') && !html.contains('…'),
                "no character the author did not write"
            );
            check!(html.contains("<br"), "explicit hard break");
        }
        "fenced-code-language-and-trailing-spaces" => {
            check!(
                html.contains("<code class=\"language-ts\">"),
                "code language metadata"
            );
            check!(
                html.contains("const count = 1;  \n</code>"),
                "code trailing spaces retained"
            );
        }
        "tilde-fence-containing-heading" => {
            check!(
                html.contains("<code class=\"language-md\"># Not a heading"),
                "tilde fence is code"
            );
            check!(
                rendered.headings.is_empty() && !html.contains("<h1>"),
                "no false heading inside tilde fence"
            );
        }
        "indented-code" => {
            check!(
                html.contains("<pre><code>const local = true;"),
                "indented code remains code"
            );
        }
        "nested-unordered-list" => {
            let second_open = html
                .match_indices("<ul>")
                .nth(1)
                .map(|(position, _)| position);
            let first_close = html.find("</ul>");
            check!(
                second_open.is_some()
                    && second_open < first_close
                    && html.matches("<ul>").count() == 2,
                "child list is nested before parent closes"
            );
            check!(
                html.contains("parent") && html.contains("child") && html.contains("sibling"),
                "all nested list text retained"
            );
        }
        "ordered-list-start" => {
            check!(
                html.contains("<ol start=\"7\">"),
                "ordered list starts at seven"
            );
        }
        "task-list" => {
            check!(
                html.matches("type=\"checkbox\"").count() == 2
                    && html.matches("disabled=\"\"").count() == 2,
                "task checkboxes are disabled read-only output"
            );
            check!(
                html.matches("checked=\"\"").count() == 1,
                "only the completed task is checked"
            );
        }
        "ordered-task-list" => {
            check!(
                html.contains("<ol>")
                    && html.matches("type=\"checkbox\"").count() == 2
                    && html.matches("disabled=\"\"").count() == 2,
                "numbered task items get disabled boxes too"
            );
            check!(
                html.matches("checked=\"\"").count() == 1,
                "only the completed numbered task is checked"
            );
        }
        "multiline-quote" => {
            check!(
                html.matches("<blockquote>").count() == 1
                    && html.contains("First line")
                    && html.contains("Second line"),
                "consecutive quote lines share one block"
            );
        }
        "table-alignment" => {
            check!(
                html.contains("<th style=\"text-align: left\">Name</th>")
                    && html.contains("<td style=\"text-align: right\">7</td>"),
                "table alignment retained"
            );
        }
        "table-escaped-pipe" => {
            check!(
                html.contains("<td>a|b</td>") && html.contains("<td>right</td>"),
                "escaped pipe stays in its cell without losing the next cell"
            );
        }
        "reference-link" => {
            check!(
                links.len() == 1
                    && links[0].label == "the guide"
                    && links[0].target == "docs/guide.md"
                    && !links[0].is_remote,
                "reference link resolves to exact local destination"
            );
        }
        "link-balanced-parentheses" => {
            check!(
                links.len() == 1 && links[0].target == "docs/a(b).md#part" && !links[0].is_remote,
                "balanced parentheses remain in destination"
            );
        }
        "local-path-and-unicode-fragment" => {
            check!(
                links.len() == 2
                    && links[0].target == "docs/guide.md#instala%C3%A7%C3%A3o"
                    && links[1].target == "#instalação",
                "exact local and Unicode fragment destinations"
            );
            check!(
                links.iter().all(|link| !link.is_remote),
                "local fragment metadata remains local"
            );
        }
        "local-and-remote-image-placeholders" => {
            check!(
                html.contains("Local image: docs/icon.png")
                    && html.contains("Remote image blocked"),
                "image placeholders remain explanatory text"
            );
            check!(
                links.len() == 2 && !links[0].is_remote && links[1].is_remote,
                "image metadata retains destination classification"
            );
        }
        "scheme-classification-difference" => {
            check!(
                links.len() == 3 && links.iter().all(|link| link.is_remote),
                "existing native scheme classification retained"
            );
            check!(
                !html.contains("<a ") && html.matches("preview-remote-link").count() == 3,
                "scheme destinations remain inert"
            );
        }
        "html-comment-containing-link" => {
            check!(
                !html.contains("hidden") && !html.contains("comment-only.md") && links.is_empty(),
                "outside comment creates neither visible text nor link metadata"
            );
            check!(
                html.contains("Before") && html.contains("after"),
                "surrounding visible text retained"
            );
        }
        "raw-html-remains-text" => {
            check!(
                html.contains("&lt;script&gt;") && html.contains("&lt;span id="),
                "raw HTML remains escaped text"
            );
            check!(
                !html.contains("<span id=\"custom\">"),
                "raw HTML does not create an anchor element"
            );
        }
        "footnotes" => {
            check!(
                html.contains("footnote-reference")
                    && html.contains("href=\"#note\"")
                    && html.contains("footnote-definition")
                    && html.contains("id=\"note\""),
                "footnote reference and destination are generated"
            );
        }
        "truncated-mid-code-input" => {
            check!(
                html.contains("<code class=\"language-ts\">")
                    && html.contains("before the cut")
                    && html.contains("</code></pre>"),
                "partial supplied code remains readable without inventing file completeness"
            );
        }
        "four-backtick-fence-comment-boundary" => {
            check!(html.contains("<code class=\"language-html\">```\n&lt;!-- visible code example --&gt;\n</code>"), "inner short fence and literal comment remain in code");
            check!(
                rendered.headings.is_empty() && links.is_empty(),
                "literal code creates no headings or links"
            );
        }
        "fence-mixed-and-content-suffixed-closers" => {
            check!(
                html.contains("~~~~ not a closer\n# still code\n</code>"),
                "mixed short and content-suffixed markers remain code"
            );
            check!(
                rendered.headings == ["Real heading"] && html.contains("<h1>Real heading</h1>"),
                "real heading starts after the actual closer"
            );
        }
        "unclosed-fence-no-invented-empty-line" => {
            check!(
                html.contains("line with spaces  \n</code></pre>")
                    && !html.contains("spaces  \n\n"),
                "final separator does not invent a code line"
            );
        }
        _ => return Err(format!("Unreviewed synthetic case id: {id}")),
    }
    Ok(checks)
}

fn run() -> Result<(), String> {
    if std::env::args_os().len() != 1 {
        return Err(
            "This QA example accepts only bounded synthetic JSON on stdin, not file paths.".into(),
        );
    }
    let mut bytes = Vec::new();
    io::stdin()
        .lock()
        .take(MAX_INPUT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err("Synthetic corpus exceeds the QA input limit.".into());
    }
    let input: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if input.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err("Unsupported synthetic corpus schema.".into());
    }
    let cases = input
        .get("cases")
        .and_then(Value::as_array)
        .ok_or("Missing synthetic cases.")?;
    if cases.len() != CASE_COUNT {
        return Err(format!(
            "Expected {CASE_COUNT} reviewed synthetic cases, received {}.",
            cases.len()
        ));
    }
    let mut ids = HashSet::new();
    let mut output = Vec::new();
    let mut assertion_count = 0;
    for case in cases {
        let id = case
            .get("id")
            .and_then(Value::as_str)
            .ok_or("Missing synthetic id.")?;
        let source = case
            .get("source")
            .and_then(Value::as_str)
            .ok_or("Missing synthetic source.")?;
        if source.len() > MAX_CASE_BYTES || !ids.insert(id) {
            return Err("Oversized or duplicate synthetic case.".into());
        }
        let rendered = render_markdown_safe(source);
        let mut assertions = verify_case(id, &rendered)?;
        if render_markdown_safe(source) != rendered {
            return Err(format!(
                "Non-deterministic native render in synthetic case {id}."
            ));
        }
        assertions.push("repeat render is deterministic");
        assertion_count += assertions.len();
        output.push(json!({
            "id": id,
            "renderedHtml": rendered.html,
            "headings": rendered.headings,
            "links": rendered.links,
            "assertions": assertions,
        }));
    }
    serde_json::to_writer(
        io::stdout().lock(),
        &json!({
            "schemaVersion": 1,
            "renderer": "hangar-preview::render_markdown_safe",
            "packageVersion": env!("CARGO_PKG_VERSION"),
            "assertionCount": assertion_count,
            "cases": output,
        }),
    )
    .map_err(|error| error.to_string())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Native synthetic renderer QA failed: {error}");
        std::process::exit(1);
    }
}
