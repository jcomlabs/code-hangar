use hangar_core::MarkdownLink;
use pulldown_cmark::{html, CowStr, Event, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedMarkdown {
    pub html: String,
    pub headings: Vec<String>,
    pub links: Vec<MarkdownLink>,
}

struct OpenLink {
    /// None for a link that sits inside a hidden comment: it is neither drawn
    /// nor listed.
    metadata_index: Option<usize>,
    remote: bool,
}

struct OpenImage {
    target: String,
    remote: bool,
    label: String,
    hidden: bool,
}

/// Consecutive text events of one run, with where each came from in the source.
/// The parser splits text at `<`, so `<!--` typed in running text arrives in
/// pieces; the comment is found in the source, never in decoded text, so an
/// entity such as `&lt;!--` is shown as written.
#[derive(Default)]
struct TextRun<'a> {
    pieces: Vec<(CowStr<'a>, std::ops::Range<usize>)>,
}

pub fn render_markdown_safe(markdown: &str) -> RenderedMarkdown {
    // A UTF-8 byte order mark (Visual Studio, Windows PowerShell 5.1
    // `-Encoding UTF8`, older Notepad) is an encoding signature, not content.
    // Left in place it hides a first-line heading and the opening `---` of front
    // matter. Only the rendered view drops it: the Source view and every save
    // keep the file's bytes as they are.
    let markdown = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let (front_matter, body) = split_front_matter(markdown);
    // HTML comments are hidden at the event level below, never by a text pass
    // before parsing: only the parser knows that `<!--` inside a code span, an
    // indented code block or a quoted fence is code the author wants shown.
    let markdown = body;
    // Smart punctuation is deliberately NOT enabled. It rewrites characters the
    // author did not write: `--offline` becomes `–offline` and `flag---never`
    // becomes `flag—never`, anywhere outside a code span. This app reads the
    // documentation of developer projects, where a command-line flag in prose is
    // ordinary — and a reader who copies `–offline` out of the reader gets a
    // command that does not run. Every renderer in this segment (GitHub, the VS
    // Code preview, Obsidian) leaves punctuation alone for the same reason.
    //
    // Rendering transforms MARKUP: `**bold**` loses its asterisks because the
    // asterisks are syntax. `--` is not syntax, it is content, and this was the
    // only place the rendered view rewrote content.
    //
    // HTML entities are unaffected — `&copy;` still becomes `©`, because that is
    // decoding what the author wrote rather than replacing it.
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(markdown, options);
    let mut events = Vec::new();
    let mut headings = Vec::new();
    let mut links = Vec::new();
    let mut heading_text: Option<String> = None;
    let mut open_links: Vec<OpenLink> = Vec::new();
    let mut open_image: Option<OpenImage> = None;
    // The raw lines of the HTML block being read, shown (as text) once its
    // comments are removed.
    let mut html_block: Option<String> = None;
    // A comment the parser did not hand over whole: one that starts after text
    // on a line, or inside an HTML block, and runs past a blank line. CommonMark
    // ends the paragraph or block there, so the rest of the comment arrives as
    // ordinary blocks. Everything is hidden until its `-->`, exactly as the
    // TypeScript renderer hides it.
    let mut open_comment = false;
    let mut in_code_block = false;
    let mut run = TextRun::default();

    for (event, range) in parser.into_offset_iter() {
        if let Event::Text(text) = &event {
            if !in_code_block && open_image.is_none() {
                run.pieces.push((text.clone(), range));
                continue;
            }
        }
        if !run.pieces.is_empty() {
            let visible = run.take_visible(markdown, &mut open_comment);
            if !visible.is_empty() {
                append_visible_text(&visible, &mut heading_text, &mut open_links, &mut links);
                events.push(Event::Text(CowStr::Boxed(visible.into_boxed_str())));
            }
        }

        if let Some(image) = open_image.as_mut() {
            match event {
                Event::Text(text) | Event::Code(text) => image.label.push_str(&text),
                Event::SoftBreak | Event::HardBreak => image.label.push(' '),
                Event::End(TagEnd::Image) => {
                    let image = open_image.take().expect("open image");
                    if image.hidden {
                        continue;
                    }
                    let label = image.label.trim();
                    links.push(MarkdownLink {
                        label: if label.is_empty() {
                            "image".to_string()
                        } else {
                            label.to_string()
                        },
                        target: image.target.clone(),
                        is_remote: image.remote,
                    });
                    let rendered = if image.remote {
                        "<span class=\"preview-blocked-inline\">Remote image blocked</span>"
                            .to_string()
                    } else {
                        format!(
                            "<span class=\"preview-local-image\">Local image: {}</span>",
                            escape_html(&image.target)
                        )
                    };
                    events.push(html_event(rendered));
                }
                _ => {}
            }
            continue;
        }

        match event {
            Event::Start(Tag::Heading { .. }) => {
                heading_text = Some(String::new());
                events.push(event);
            }
            Event::End(TagEnd::Heading(level)) => {
                if let Some(text) = heading_text.take() {
                    let text = text.trim();
                    if !text.is_empty() {
                        headings.push(text.to_string());
                    }
                }
                events.push(Event::End(TagEnd::Heading(level)));
            }
            Event::Start(Tag::Link { .. }) if open_comment => open_links.push(OpenLink {
                metadata_index: None,
                remote: false,
            }),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let target = dest_url.to_string();
                let remote = is_remote_target(&target);
                let metadata_index = links.len();
                links.push(MarkdownLink {
                    label: String::new(),
                    target: target.clone(),
                    is_remote: remote,
                });
                open_links.push(OpenLink {
                    metadata_index: Some(metadata_index),
                    remote,
                });
                if remote {
                    events.push(html_event(
                        "<span class=\"preview-remote-link\" data-help=\"Web links are turned off here. Code Hangar never opens a web address from a preview.\">"
                            .to_string(),
                    ));
                } else {
                    events.push(html_event(format!(
                        "<a href=\"#\" data-local-path=\"{}\">",
                        escape_attr(&target)
                    )));
                }
            }
            Event::End(TagEnd::Link) => {
                if let Some(link) = open_links
                    .pop()
                    .filter(|link| link.metadata_index.is_some())
                {
                    events.push(html_event(if link.remote {
                        "</span>".to_string()
                    } else {
                        "</a>".to_string()
                    }));
                }
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let target = dest_url.to_string();
                open_image = Some(OpenImage {
                    remote: is_remote_target(&target),
                    target,
                    label: String::new(),
                    hidden: open_comment,
                });
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                in_code_block = true;
                events.push(Event::Start(Tag::CodeBlock(kind)));
            }
            Event::End(TagEnd::CodeBlock) => {
                in_code_block = false;
                events.push(Event::End(TagEnd::CodeBlock));
            }
            Event::Start(Tag::HtmlBlock) => html_block = Some(String::new()),
            Event::Html(raw) if html_block.is_some() => {
                if let Some(block) = html_block.as_mut() {
                    block.push_str(&raw);
                }
            }
            Event::End(TagEnd::HtmlBlock) => {
                let visible =
                    remove_html_comments(&html_block.take().unwrap_or_default(), &mut open_comment);
                if !visible.trim().is_empty() {
                    push_html_links(&visible, &mut links);
                    append_visible_text(&visible, &mut heading_text, &mut open_links, &mut links);
                    events.push(Event::Text(CowStr::Boxed(visible.into_boxed_str())));
                }
            }
            // A comment the author wrote in running text: the parser hands it
            // over whole, even across lines, and never from inside code. Raw
            // HTML met while a comment is still open is part of that comment.
            Event::Html(raw) | Event::InlineHtml(raw)
                if open_comment || raw.starts_with("<!--") =>
            {
                let visible = remove_html_comments(&raw, &mut open_comment);
                if !visible.is_empty() {
                    push_html_links(&visible, &mut links);
                    append_visible_text(&visible, &mut heading_text, &mut open_links, &mut links);
                    events.push(Event::Text(CowStr::Boxed(visible.into_boxed_str())));
                }
            }
            // Any other raw HTML stays visible as text, never as markup.
            Event::Html(raw) | Event::InlineHtml(raw) => {
                push_html_links(&raw, &mut links);
                append_visible_text(&raw, &mut heading_text, &mut open_links, &mut links);
                events.push(Event::Text(raw));
            }
            // Code (a span, or a code block's text) is never searched for a
            // comment start; only the end of one that is already open.
            // The rest of a code span that closes an open comment stays hidden
            // with it: half a span is not code anyone wrote.
            Event::Code(code) if open_comment => {
                if code.contains("-->") {
                    open_comment = false;
                }
            }
            // Text reaching this arm is a code block's (running text is taken
            // as a run above). What follows the closing marker is code again.
            Event::Text(code) if open_comment => {
                if let Some(end) = code.find("-->") {
                    open_comment = false;
                    let after = &code[end + 3..];
                    if !after.is_empty() {
                        events.push(Event::Text(CowStr::Boxed(after.into())));
                    }
                }
            }
            Event::Text(text) => {
                append_visible_text(&text, &mut heading_text, &mut open_links, &mut links);
                events.push(Event::Text(text));
            }
            Event::Code(code) => {
                append_visible_text(&code, &mut heading_text, &mut open_links, &mut links);
                events.push(Event::Code(code));
            }
            Event::SoftBreak
            | Event::HardBreak
            | Event::FootnoteReference(_)
            | Event::TaskListMarker(_)
            | Event::Rule
                if open_comment => {}
            Event::SoftBreak => {
                append_visible_text(" ", &mut heading_text, &mut open_links, &mut links);
                events.push(Event::SoftBreak);
            }
            Event::HardBreak => {
                append_visible_text(" ", &mut heading_text, &mut open_links, &mut links);
                events.push(Event::HardBreak);
            }
            other => events.push(other),
        }
    }
    if !run.pieces.is_empty() {
        let visible = run.take_visible(markdown, &mut open_comment);
        if !visible.is_empty() {
            events.push(Event::Text(CowStr::Boxed(visible.into_boxed_str())));
        }
    }

    let mut rendered_html = front_matter;
    html::push_html(&mut rendered_html, events.into_iter());

    RenderedMarkdown {
        html: rendered_html,
        headings,
        links,
    }
}

fn html_event(html: String) -> Event<'static> {
    Event::Html(CowStr::Boxed(html.into_boxed_str()))
}

/// Images and links written as HTML inside Markdown (`<img src="...">`,
/// `<a href="...">`): each local target is recorded like a Markdown link, so
/// the files a README shows count as linked (FN-12). Nothing is rendered or
/// fetched: the HTML still shows as text, and web addresses are not recorded.
fn push_html_links(html: &str, links: &mut Vec<MarkdownLink>) {
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find('<') {
        let start = at + found + 1;
        let end = lower[start..]
            .find('>')
            .map_or(lower.len(), |end| start + end);
        let tag = &lower[start..end];
        let name_end = tag
            .find(|ch: char| ch.is_ascii_whitespace() || ch == '/')
            .unwrap_or(tag.len());
        let attribute = match &tag[..name_end] {
            "img" | "source" => Some("src"),
            "a" => Some("href"),
            _ => None,
        };
        if let Some(attribute) = attribute {
            if let Some(target) =
                html_attribute(&html[start..end], &tag[name_end..], name_end, attribute)
            {
                let target = target.replace("&amp;", "&");
                let target = target.trim();
                if !target.is_empty() && !target.starts_with('#') && !is_remote_target(target) {
                    links.push(MarkdownLink {
                        label: String::new(),
                        target: target.to_string(),
                        is_remote: false,
                    });
                }
            }
        }
        at = end.max(start);
        if at >= lower.len() {
            break;
        }
    }
}

/// The value of `attribute` in one tag's attributes (`rest`, lower case, which
/// begins `offset` bytes into `original`), taken from the original text so its
/// letter case is kept. Quoted with `"` or `'`, or bare up to a space.
fn html_attribute<'a>(
    original: &'a str,
    rest: &str,
    offset: usize,
    attribute: &str,
) -> Option<&'a str> {
    let mut search = 0;
    while let Some(found) = rest[search..].find(attribute) {
        let name_at = search + found;
        let before_ok = name_at == 0
            || rest.as_bytes()[name_at - 1].is_ascii_whitespace()
            || rest.as_bytes()[name_at - 1] == b'/';
        let mut index = name_at + attribute.len();
        let bytes = rest.as_bytes();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if before_ok && index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            let value_start = offset + index;
            return match bytes.get(index) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let inner = value_start + 1;
                    let close = original[inner..].find(quote as char)?;
                    Some(&original[inner..inner + close])
                }
                Some(_) => {
                    let len = original[value_start..]
                        .find(|ch: char| ch.is_ascii_whitespace() || ch == '>')
                        .unwrap_or(original.len() - value_start);
                    Some(&original[value_start..value_start + len])
                }
                None => None,
            };
        }
        search = name_at + attribute.len();
    }
    None
}

fn append_visible_text(
    text: &str,
    heading_text: &mut Option<String>,
    open_links: &mut [OpenLink],
    links: &mut [MarkdownLink],
) {
    if let Some(heading) = heading_text.as_mut() {
        heading.push_str(text);
    }
    if let Some(index) = open_links.last().and_then(|link| link.metadata_index) {
        links[index].label.push_str(text);
    }
}

impl TextRun<'_> {
    /// The run's text with comments removed, emptying the run. Pieces that are
    /// written in the source exactly as they read, and follow one another in
    /// it, are searched together; an entity or an escape is shown (or hidden,
    /// inside an open comment) as a whole and never starts or ends a comment.
    fn take_visible(&mut self, source: &str, open_comment: &mut bool) -> String {
        let mut visible = String::new();
        let mut group = String::new();
        let mut group_end: Option<usize> = None;
        for (text, range) in self.pieces.drain(..) {
            let literal = source.get(range.clone()) == Some(&*text);
            if !literal || group_end != Some(range.start) {
                visible.push_str(&remove_html_comments(&group, open_comment));
                group.clear();
                group_end = None;
            }
            if literal {
                group.push_str(&text);
                group_end = Some(range.end);
            } else if !*open_comment {
                visible.push_str(&text);
            }
        }
        visible.push_str(&remove_html_comments(&group, open_comment));
        visible
    }
}

/// The YAML block some Markdown files open with. It is metadata, not prose: one
/// file in eight under a real AI project folder starts with one (skills, agents
/// and commands all do), and parsing it as Markdown produced a stray thematic
/// break followed by a heading made of the file's own keys.
///
/// Returns the rendered metadata block and the document that follows it. The
/// values are escaped and never parsed as Markdown: this is what the author
/// wrote in the header, shown as it stands.
fn split_front_matter(markdown: &str) -> (String, &str) {
    let mut lines = markdown.split_inclusive('\n');
    let Some(first) = lines.next() else {
        return (String::new(), markdown);
    };
    if first.trim_end() != "---" {
        return (String::new(), markdown);
    }

    let mut consumed = first.len();
    let mut entries: Vec<&str> = Vec::new();
    for line in lines {
        consumed += line.len();
        let trimmed = line.trim_end();
        if trimmed == "---" || trimmed == "..." {
            return (render_front_matter(&entries), &markdown[consumed..]);
        }
        entries.push(trimmed);
    }
    // An opening delimiter with no closing one is not front matter; it is a
    // document that happens to start with a thematic break.
    (String::new(), markdown)
}

fn render_front_matter(entries: &[&str]) -> String {
    let mut pairs: Vec<(&str, String)> = Vec::new();
    let mut flat = !entries.is_empty();
    for entry in entries {
        if entry.trim().is_empty() {
            continue;
        }
        match front_matter_pair(entry) {
            Some(pair) => pairs.push(pair),
            // Nested or list-shaped YAML is shown verbatim rather than
            // flattened into pairs it does not have.
            None => {
                flat = false;
                break;
            }
        }
    }

    let mut body = String::new();
    if flat && !pairs.is_empty() {
        body.push_str("<dl>");
        for (key, value) in &pairs {
            body.push_str(&format!(
                "<dt>{}</dt><dd>{}</dd>",
                escape_html(key),
                escape_html(value)
            ));
        }
        body.push_str("</dl>");
    } else {
        body.push_str("<pre><code>");
        for entry in entries {
            body.push_str(&escape_html(entry));
            body.push('\n');
        }
        body.push_str("</code></pre>");
    }
    format!(
        "<div class=\"markdown-frontmatter\"><p class=\"markdown-frontmatter-label\">Front matter</p>{body}</div>"
    )
}

/// A `key: value` line with nothing indented in front of it.
fn front_matter_pair(entry: &str) -> Option<(&str, String)> {
    let colon = entry.find(':')?;
    let key = &entry[..colon];
    if key.is_empty()
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    {
        return None;
    }
    let value = entry[colon + 1..].trim();
    let unquoted = match value.chars().next() {
        Some(quote @ ('"' | '\'')) if value.len() > 1 && value.ends_with(quote) => {
            &value[1..value.len() - 1]
        }
        _ => value,
    };
    Some((key, unquoted.to_string()))
}

/// Raw HTML or running text with its comments removed. It never sees a code
/// span or a code block. `open_comment` says whether a comment is already open
/// when the text starts and is left saying whether one is still open at its
/// end: a comment runs until its `-->`, across blank lines and blocks, and to
/// the end of the document when it never closes.
fn remove_html_comments(raw: &str, open_comment: &mut bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    loop {
        if *open_comment {
            match rest.find("-->") {
                Some(end) => {
                    rest = &rest[end + 3..];
                    *open_comment = false;
                }
                None => return out,
            }
        }
        match rest.find("<!--") {
            Some(start) => {
                out.push_str(&rest[..start]);
                rest = &rest[start + 4..];
                *open_comment = true;
            }
            None => {
                out.push_str(rest);
                return out;
            }
        }
    }
}
fn is_remote_target(target: &str) -> bool {
    let lower = target.trim().to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("data:")
    {
        return true;
    }
    let colon = lower.find(':');
    let slash = lower.find(['/', '\\']).unwrap_or(usize::MAX);
    colon.is_some_and(|index| index < slash)
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn escape_attr(input: &str) -> String {
    escape_html(input).replace('`', "&#96;")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A command-line flag written in prose must survive being read. This app's
    /// whole subject is developer projects, whose documentation is full of them,
    /// and a reader who copies `–offline` out of the preview gets a command that
    /// does not run.
    #[test]
    fn a_command_line_flag_in_prose_is_not_rewritten() {
        let rendered = render_markdown_safe(
            "Run it with --offline and --locked.\n\nUse --no-verify---never in CI.\n\nA range 1--5.",
        );
        assert!(rendered.html.contains("--offline"), "{}", rendered.html);
        assert!(rendered.html.contains("--locked"), "{}", rendered.html);
        assert!(
            rendered.html.contains("--no-verify---never"),
            "{}",
            rendered.html
        );
        assert!(rendered.html.contains("1--5"), "{}", rendered.html);
        for rewritten in ['\u{2013}', '\u{2014}'] {
            assert!(!rendered.html.contains(rewritten), "{}", rendered.html);
        }
    }

    /// Quotes and ellipses are left as written too — the same rule, and the
    /// reason is the same: this view transforms markup, not content.
    #[test]
    fn quotes_and_ellipses_are_left_as_the_author_typed_them() {
        let rendered = render_markdown_safe("\"Quoted\" and 'single' and ... ellipsis.");
        // A straight quote is not markup, so it reaches the reader as itself.
        assert!(rendered.html.contains("\"Quoted\""), "{}", rendered.html);
        assert!(rendered.html.contains("'single'"), "{}", rendered.html);
        assert!(rendered.html.contains("..."), "{}", rendered.html);
        for rewritten in ['\u{201C}', '\u{201D}', '\u{2018}', '\u{2019}', '\u{2026}'] {
            assert!(!rendered.html.contains(rewritten), "{}", rendered.html);
        }
    }

    /// Decoding an entity is not the same as replacing a character: `&copy;` is
    /// the author asking for `©`, so it still resolves.
    #[test]
    fn an_html_entity_the_author_wrote_still_resolves() {
        assert!(render_markdown_safe("A &copy; 2026 notice.")
            .html
            .contains('\u{00A9}'));
    }

    #[test]
    fn front_matter_becomes_metadata_instead_of_a_rule_and_a_garbled_heading() {
        let rendered = render_markdown_safe(
            "---\nname: code-review\ndescription: \"Reviews a change\"\n---\n\n# Title\n\nBody.",
        );

        assert!(rendered.html.starts_with(
            "<div class=\"markdown-frontmatter\"><p class=\"markdown-frontmatter-label\">Front matter</p><dl>"
        ));
        assert!(rendered.html.contains(
            "<dt>name</dt><dd>code-review</dd><dt>description</dt><dd>Reviews a change</dd>"
        ));
        assert!(rendered.html.contains("<h1>Title</h1>"));
        // The failure this replaces: a thematic break, then a heading made of
        // the file's own keys, then the real title.
        assert!(!rendered.html.contains("<hr"));
        assert_eq!(rendered.headings, ["Title"]);
    }

    #[test]
    fn nested_front_matter_is_shown_as_written_rather_than_flattened() {
        let rendered = render_markdown_safe("---\ntools:\n  - read\n  - write\n---\n\nBody.");

        assert!(rendered
            .html
            .contains("<pre><code>tools:\n  - read\n  - write\n</code></pre>"));
        assert!(!rendered.html.contains("<dl>"));
        assert!(rendered.html.contains("<p>Body.</p>"));
    }

    #[test]
    fn front_matter_cannot_smuggle_markup_or_swallow_a_document() {
        let rendered = render_markdown_safe("---\nname: <script>alert(1)</script>\n---\n\nBody.");
        assert!(!rendered.html.contains("<script>"));
        assert!(rendered.html.contains("&lt;script&gt;"));

        // An unterminated block is a document that starts with a rule, not a
        // header that eats the whole file.
        let unterminated = render_markdown_safe("---\n\n# Still a document\n\nBody.");
        assert!(!unterminated.html.contains("markdown-frontmatter"));
        assert!(unterminated.html.contains("<h1>Still a document</h1>"));

        // A rule in the middle of a document is still a rule.
        let middle = render_markdown_safe("Intro\n\n---\n\nBody.");
        assert!(!middle.html.contains("markdown-frontmatter"));
        assert!(middle.html.contains("<hr"));
    }

    /// Footnote references are the only place this renderer lets a real `href`
    /// through: every ordinary link is intercepted and rewritten to `href="#"`,
    /// while a footnote arrives as its own event and reaches the HTML writer
    /// untouched. Measured across the Markdown on one real machine, three files
    /// produced one. So the label — which the author controls — has to be proven
    /// unable to leave the attribute it is written into.
    #[test]
    fn a_footnote_label_cannot_break_out_of_its_own_link() {
        for label in [
            "\"onmouseover=\"alert(1)",
            "'><script>alert(1)</script>",
            "x\" onload=\"alert(1)",
            "javascript:alert(1)",
        ] {
            let rendered = render_markdown_safe(&format!("Text[^{label}].\n\n[^{label}]: Detail."));
            assert!(!rendered.html.contains("<script"), "{}", rendered.html);
            // An event handler has to be checked as an attribute NAME, not as a
            // substring: `&quot; onload=&quot;` inside a correctly escaped value
            // contains the same characters and is inert. Quoted values are
            // removed first, so only real names remain.
            for tag in rendered.html.split('<').skip(1) {
                let Some(end) = tag.find('>') else { continue };
                let mut skeleton = String::new();
                let mut inside_value = false;
                for character in tag[..end].chars() {
                    if character == '"' {
                        inside_value = !inside_value;
                    } else if !inside_value {
                        skeleton.push(character);
                    }
                }
                assert!(
                    !skeleton.to_ascii_lowercase().contains(" on"),
                    "an event handler reached a real tag: {}",
                    rendered.html
                );
            }
            // Every href it emits stays a same-document fragment, which is all
            // the reader's click handler will follow.
            for chunk in rendered.html.split("href=\"").skip(1) {
                let value = chunk.split('"').next().unwrap_or_default();
                assert!(
                    value.starts_with('#'),
                    "href {value:?} escaped the document: {}",
                    rendered.html
                );
            }
        }
    }

    #[test]
    fn escapes_scripts() {
        let rendered = render_markdown_safe("# Hi\n<script>alert(1)</script>");
        assert!(!rendered.html.contains("<script>"));
        assert!(rendered.html.contains("&lt;script&gt;"));
    }

    #[test]
    fn blocks_remote_images() {
        let rendered = render_markdown_safe("![x](https://example.invalid/a.png)");
        assert!(!rendered.html.contains("https://example.invalid/a.png"));
        assert!(rendered.html.contains("Remote image blocked"));
        assert_eq!(rendered.links[0].label, "x");
        assert!(rendered.links[0].is_remote);
    }

    #[test]
    fn renders_common_markdown_without_literal_markers() {
        let rendered = render_markdown_safe(
            "> _Read this first._\n\n1. **Open** the project\n2. Review ~~old~~ notes",
        );

        assert!(rendered.html.contains("<blockquote>"));
        assert!(rendered.html.contains("<em>Read this first.</em>"));
        assert!(rendered.html.contains("<ol>"));
        assert!(rendered.html.contains("<strong>Open</strong>"));
        assert!(rendered.html.contains("<del>old</del>"));
        assert!(!rendered.html.contains("_Read this first._"));
    }

    #[test]
    fn renders_pipe_tables() {
        let rendered =
            render_markdown_safe("| Name | Status |\n| --- | --- |\n| README | **clean** |");

        assert!(rendered.html.contains("<table>"));
        assert!(rendered.html.contains("<th>Name</th>"));
        assert!(rendered.html.contains("<td><strong>clean</strong></td>"));
        assert!(!rendered.html.contains("| Name | Status |"));
    }

    #[test]
    fn keeps_local_links_clickable_and_remote_links_inert() {
        let rendered = render_markdown_safe(
            "Read [the guide](docs/guide.md) and [the website](https://example.invalid).",
        );

        assert!(rendered.html.contains("data-local-path=\"docs/guide.md\""));
        assert!(rendered.html.contains("preview-remote-link"));
        // Hover help goes through the app's status line, never a native tooltip (UI-2).
        assert!(rendered
            .html
            .contains("data-help=\"Web links are turned off here."));
        assert!(!rendered.html.contains("title="));
        assert!(!rendered.html.contains("href=\"https://example.invalid\""));
        assert_eq!(rendered.links.len(), 2);
        assert_eq!(rendered.links[0].label, "the guide");
        assert_eq!(rendered.links[1].label, "the website");
    }

    #[test]
    fn hides_html_comments_without_parsing_their_markdown() {
        let rendered = render_markdown_safe(
            "Before <!-- private note --> after\n<!-- hidden\n![internal](docs/private.png)\n-->\nVisible",
        );

        assert!(rendered.html.contains("Before  after"));
        assert!(rendered.html.contains("Visible"));
        assert!(!rendered.html.contains("private note"));
        assert!(!rendered.html.contains("hidden"));
        assert!(rendered.links.is_empty());
    }

    #[test]
    fn keeps_html_comment_syntax_visible_inside_code_fences() {
        let rendered = render_markdown_safe("```html\n<!-- example -->\n```");

        assert!(rendered.html.contains("&lt;!-- example --&gt;"));
    }

    #[test]
    fn long_backtick_fence_keeps_short_and_mixed_marker_examples_literal() {
        let rendered = render_markdown_safe(
            "````html\n```\n<!-- short marker example -->\n~~~\n<!-- mixed marker example -->\n````\n<!-- outside hidden -->\nVisible",
        );

        assert!(rendered
            .html
            .contains("&lt;!-- short marker example --&gt;"));
        assert!(rendered
            .html
            .contains("&lt;!-- mixed marker example --&gt;"));
        assert!(!rendered.html.contains("outside hidden"));
        assert!(rendered.html.contains("Visible"));
    }

    #[test]
    fn tilde_fence_keeps_mixed_or_short_markers_until_a_long_enough_closer() {
        let rendered = render_markdown_safe(
            "~~~~html\n```\n<!-- backtick example -->\n~~~\n<!-- short tilde example -->\n~~~~~  \n<!-- outside hidden -->\nVisible",
        );

        assert!(rendered.html.contains("&lt;!-- backtick example --&gt;"));
        assert!(rendered.html.contains("&lt;!-- short tilde example --&gt;"));
        assert!(!rendered.html.contains("outside hidden"));
        assert!(rendered.html.contains("Visible"));
    }

    #[test]
    fn fence_with_trailing_content_is_not_a_closing_fence() {
        let rendered = render_markdown_safe(
            "```html\n```still-code\n<!-- still a code example -->\n```\n<!-- outside hidden -->\nVisible",
        );

        assert!(rendered.html.contains("```still-code"));
        assert!(rendered
            .html
            .contains("&lt;!-- still a code example --&gt;"));
        assert!(!rendered.html.contains("outside hidden"));
        assert!(rendered.html.contains("Visible"));
    }

    /// A byte order mark is an encoding signature. It used to hide the first
    /// heading and turn front matter into a garbled heading of its keys.
    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_heading() {
        for text in ["\u{feff}# Title\n\nBody.", "\u{feff}# Title\r\n\r\nBody."] {
            let rendered = render_markdown_safe(text);
            assert!(
                rendered.html.contains("<h1>Title</h1>"),
                "{}",
                rendered.html
            );
            assert_eq!(rendered.headings, ["Title"]);
            assert!(!rendered.html.contains('\u{feff}'));
        }
    }

    #[test]
    fn a_byte_order_mark_does_not_break_front_matter() {
        let rendered = render_markdown_safe(
            "\u{feff}---\r\nname: helper\r\ndescription: Does things\r\n---\r\n\r\n# Skill\r\n",
        );
        assert!(
            rendered.html.contains("markdown-frontmatter"),
            "{}",
            rendered.html
        );
        assert!(rendered.html.contains("<dt>name</dt><dd>helper</dd>"));
        assert_eq!(rendered.headings, ["Skill"]);
        assert!(!rendered.html.contains("<h2>"));
        // Only one mark is a signature; a second is content and stays.
        let twice = render_markdown_safe("\u{feff}\u{feff}text");
        assert!(twice.html.contains('\u{feff}'));
    }

    /// `<!--` written as code is code. A text pass before parsing used to start
    /// a "comment" there and silently drop the rest of the document.
    #[test]
    fn a_comment_marker_inside_a_code_span_is_shown_and_hides_nothing() {
        let rendered = render_markdown_safe(
            "Wrap private notes in `<!--` so the model skips them.\n\n## Build\n\nRun cargo build.\n\n## Test\n\nRun cargo test.\n",
        );
        assert!(
            rendered.html.contains("<code>&lt;!--</code>"),
            "{}",
            rendered.html
        );
        assert_eq!(rendered.headings, ["Build", "Test"]);
        assert!(rendered.html.contains("Run cargo test."));

        let whole = render_markdown_safe("Use `<!-- x -->` to hide a note.");
        assert!(
            whole.html.contains("<code>&lt;!-- x --&gt;</code>"),
            "{}",
            whole.html
        );
    }

    #[test]
    fn a_comment_marker_in_indented_code_is_shown_and_hides_nothing() {
        let rendered =
            render_markdown_safe("Intro.\n\n    <!-- indented code\n\n## After\n\nText.");
        assert!(
            rendered.html.contains("&lt;!-- indented code"),
            "{}",
            rendered.html
        );
        assert_eq!(rendered.headings, ["After"]);
    }

    #[test]
    fn a_comment_marker_in_a_quoted_fence_is_shown_and_hides_nothing() {
        let rendered = render_markdown_safe("> ```html\n> <!-- open\n> ```\n\n## After\n\nText.");
        assert!(rendered.html.contains("&lt;!-- open"), "{}", rendered.html);
        assert_eq!(rendered.headings, ["After"]);
    }

    /// The old pass also let a later `-->` (a mermaid arrow) end its fake
    /// comment in the middle of a fence, inverting fence tracking from then on.
    #[test]
    fn a_mermaid_arrow_after_an_inline_code_marker_stays_in_its_fence() {
        let rendered = render_markdown_safe(
            "Mark notes with `<!--`.\n\n```mermaid\nA --> B\n```\n\n## After\n\n<!-- hidden -->\nVisible",
        );
        assert!(rendered.html.contains("A --&gt; B"), "{}", rendered.html);
        assert_eq!(rendered.headings, ["After"]);
        assert!(!rendered.html.contains("hidden"));
        assert!(rendered.html.contains("Visible"));
    }

    /// CommonMark ends a paragraph, a list item or an HTML block at a blank
    /// line, so a comment that starts after text (or inside `<details>`) and
    /// runs past one never reaches the renderer as a comment. Its second half
    /// used to be shown, and a link in it was drawn and listed.
    #[test]
    fn a_comment_that_runs_past_a_blank_line_stays_hidden() {
        let paragraph =
            render_markdown_safe("Notes <!-- draft\n\nprivate [x](../secret.md) -->\ntail");
        assert!(paragraph.html.contains("Notes"), "{}", paragraph.html);
        assert!(!paragraph.html.contains("draft"), "{}", paragraph.html);
        assert!(!paragraph.html.contains("private"), "{}", paragraph.html);
        assert!(!paragraph.html.contains("--&gt;"), "{}", paragraph.html);
        assert!(!paragraph.html.contains("&lt;!--"), "{}", paragraph.html);
        assert!(paragraph.html.contains("tail"), "{}", paragraph.html);
        assert!(paragraph.links.is_empty(), "{:?}", paragraph.links);

        let status = render_markdown_safe(
            "Status: done <!-- internal note\n\nsecret plan [x](private.md) -->\n\nAfter",
        );
        assert!(status.html.contains("Status: done"), "{}", status.html);
        assert!(!status.html.contains("secret"), "{}", status.html);
        assert!(!status.html.contains("internal"), "{}", status.html);
        assert!(status.links.is_empty());
        assert!(status.html.contains("After"));

        let details =
            render_markdown_safe("<details>\n<!-- hidden a\n\nhidden b -->\n</details>\n\nAfter");
        assert!(!details.html.contains("hidden"), "{}", details.html);
        assert!(details.html.contains("&lt;details&gt;"), "{}", details.html);
        assert!(details.html.contains("After"));

        let div = render_markdown_safe("<div>\n<!-- a\n\nsecret -->\n</div>\n\nAfter");
        assert!(!div.html.contains("secret"), "{}", div.html);
        assert!(div.html.contains("After"));

        let item = render_markdown_safe("- item <!-- a\n\n  still hidden -->\n\nAfter");
        assert!(item.html.contains("item"), "{}", item.html);
        assert!(!item.html.contains("still hidden"), "{}", item.html);
        assert!(item.html.contains("After"));

        // A heading, an image and a task box inside the comment are hidden too.
        let blocks = render_markdown_safe(
            "Intro <!-- a\n\n# Secret heading\n\n![img](p.png)\n\n- [ ] task\n\n-->\n\n# Shown",
        );
        assert_eq!(blocks.headings, ["Shown"]);
        assert!(!blocks.html.contains("Secret"), "{}", blocks.html);
        assert!(!blocks.html.contains("checkbox"), "{}", blocks.html);
        assert!(blocks.links.is_empty(), "{:?}", blocks.links);
    }

    #[test]
    fn an_unclosed_inline_comment_hides_the_rest_of_the_document() {
        let rendered = render_markdown_safe("Visible <!-- never closed\n\n# Hidden\n\n[x](a.md)");
        assert!(rendered.html.contains("Visible"), "{}", rendered.html);
        assert!(!rendered.html.contains("never"), "{}", rendered.html);
        assert!(!rendered.html.contains("Hidden"), "{}", rendered.html);
        assert!(rendered.headings.is_empty());
        assert!(rendered.links.is_empty());
    }

    /// Only what the author typed as `<!--` opens a comment. An entity, a lone
    /// `<` or a code span that mentions the marker is shown as written.
    #[test]
    fn a_comment_marker_the_author_did_not_type_as_markup_opens_nothing() {
        let entity = render_markdown_safe("Say &lt;!-- this\n\nAfter");
        assert!(entity.html.contains("this"), "{}", entity.html);
        assert!(entity.html.contains("After"));

        let less = render_markdown_safe("a < b and c > d\n\nAfter");
        assert!(less.html.contains("a &lt; b"), "{}", less.html);
        assert!(less.html.contains("After"));

        // A mermaid arrow in a later fence does not end a comment that was
        // never opened, and a fence inside an open comment is hidden with it.
        let fenced = render_markdown_safe("Intro <!-- a\n\n```\nsecret --> code\n```\n\nAfter");
        assert!(!fenced.html.contains("secret"), "{}", fenced.html);
        assert!(fenced.html.contains(" code"), "{}", fenced.html);
        assert!(fenced.html.contains("After"));
    }

    #[test]
    fn real_comments_stay_hidden_in_every_position() {
        // A comment spanning lines inside a paragraph.
        let paragraph = render_markdown_safe("Keep <!-- a\nsecret --> this.");
        assert!(!paragraph.html.contains("secret"), "{}", paragraph.html);
        assert!(paragraph.html.contains("Keep"));
        assert!(paragraph.html.contains("this."));
        // A comment in a heading.
        let heading = render_markdown_safe("# Title <!-- draft -->");
        assert_eq!(heading.headings, ["Title"]);
        assert!(!heading.html.contains("draft"));
        // A comment block that never closes runs to the end, as in CommonMark.
        let unclosed = render_markdown_safe("Visible\n\n<!-- never closed\n\n# Hidden heading");
        assert!(unclosed.html.contains("Visible"));
        assert!(
            !unclosed.html.contains("Hidden heading"),
            "{}",
            unclosed.html
        );
        // Text after a closing marker on the same line is still shown.
        let after = render_markdown_safe("<!-- note --> tail text\n\nNext");
        assert!(!after.html.contains("note"), "{}", after.html);
        assert!(after.html.contains("tail text"));
        // A comment in a list item and in a quote.
        let nested = render_markdown_safe("- item <!-- private -->\n\n> quote <!-- private2 -->");
        assert!(!nested.html.contains("private"), "{}", nested.html);
        assert!(nested.html.contains("item"));
        assert!(nested.html.contains("quote"));
        // Other raw HTML is still visible text, never markup.
        let raw = render_markdown_safe("<div>\n<!-- gone -->\nshown\n</div>");
        assert!(!raw.html.contains("gone"), "{}", raw.html);
        assert!(raw.html.contains("&lt;div&gt;"));
        assert!(raw.html.contains("shown"));
    }

    /// The stylesheet has to hide the bullet on a task item, or the reader shows
    /// a dot AND a box. It can only do that if it can SELECT the item — so the
    /// exact shape emitted here is a contract the CSS depends on, and it is not
    /// the shape the TypeScript renderer emits (that one adds
    /// `class="task-list-item"`). Styling keyed on that class silently did
    /// nothing here, which is precisely the bug this pins.
    /// UI-2: a task box in a numbered list renders like one in a bullet list,
    /// here and in the app's other renderer (markdown.ts, corpus case
    /// `ordered-task-list`).
    #[test]
    fn a_numbered_task_item_gets_its_box_too() {
        let rendered = render_markdown_safe("1. [x] Reviewed\n2. [ ] Pending\n");
        assert!(rendered.html.contains("<ol>"), "{}", rendered.html);
        assert_eq!(rendered.html.matches(r#"type="checkbox""#).count(), 2);
        assert_eq!(rendered.html.matches("checked").count(), 1);
        assert!(!rendered.html.contains("[x]") && !rendered.html.contains("[ ]"));
    }

    #[test]
    fn a_task_item_puts_its_box_where_the_stylesheet_can_find_it() {
        let rendered = render_markdown_safe("- [ ] Open item\n- [x] Done item\n");

        // The box is a DIRECT child of the item: `li:has(> input[type=...])`
        // matches only because nothing sits between the two tags.
        assert!(
            rendered.html.contains("<li><input"),
            "the checkbox must open the list item, got: {}",
            rendered.html
        );
        assert!(rendered.html.contains(r#"type="checkbox""#));
        // Read-only on purpose: this shows what the author wrote.
        assert!(rendered.html.contains("disabled"));
        // A ticked box has to stay distinguishable from an empty one.
        assert!(rendered.html.contains("checked"));

        // And the negative half of the contract: no class to hook, which is why
        // the stylesheet must key on the shape.
        assert!(
            !rendered.html.contains("task-list-item"),
            "if this renderer starts labelling items, the CSS can be simplified"
        );
    }

    /// FN-12: images and links written as HTML inside Markdown count as links
    /// to their local targets; web addresses and anchors are not recorded,
    /// nothing is rendered as markup, and commented-out HTML counts for nothing.
    #[test]
    fn html_images_and_links_in_markdown_are_recorded_as_local_links() {
        let rendered = render_markdown_safe(
            "<p align=\"center\"><img src=\"assets/logo.png\" width=\"200\"></p>\n\n\
             Text with <img SRC='docs/Demo.GIF'> and <a href=docs/guide.md>a guide</a>.\n\n\
             <a href=\"https://example.com/x.png\">web</a> <a href=\"#top\">top</a>\n\n\
             <!-- <img src=\"old/hidden.png\"> -->\n\n\
             <picture><source srcset=\"x.webp\" src=\"media/clip.mp4\"></picture>\n",
        );
        let local: Vec<&str> = rendered
            .links
            .iter()
            .filter(|link| !link.is_remote)
            .map(|link| link.target.as_str())
            .collect();
        assert_eq!(
            local,
            vec![
                "assets/logo.png",
                "docs/Demo.GIF",
                "docs/guide.md",
                "media/clip.mp4"
            ]
        );
        assert!(rendered
            .links
            .iter()
            .all(|link| !link.target.contains("example.com")));
        assert!(!rendered.html.contains("<img"), "{}", rendered.html);
        assert!(
            !rendered.html.contains("<a href=\"docs"),
            "{}",
            rendered.html
        );
    }
}
