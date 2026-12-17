//! A note as HTML, for the reading view and the right half of the split view.
//!
//! Rendered here rather than in the webview because the webview holds the whole vault behind `invoke`, and a note is
//! somebody's text that may contain HTML of its own: whatever reaches the page goes through `ammonia` first, with an
//! allow-list that names every tag, attribute and class the preview uses. The window's CSP (`script-src 'self'`,
//! `img-src 'self'`) stays as it is.
//!
//! The dialect is OKF's (v0.3 §4.2): CommonMark with GFM tables and footnotes, plus task lists and strikethrough,
//! which read fine as plain text where they are not supported. `[[wikilinks]]` written by other tools are shown as
//! links so a vault from elsewhere is readable, but Jott never writes them.
//!
//! Each top-level block carries the line it starts on (`data-line`, 1-based, counted in the whole note including its
//! frontmatter), so the preview can follow the editor's scroll position and a click can put the caret on that line.
//! The frontmatter is not rendered: the window shows it as OKF fields, not as a paragraph of YAML.

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

/// The note as sanitised HTML.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rendered {
    pub html: String,
}

/// Render a note's text. Pure: no file is read, and links are left for the window to resolve.
pub fn render(text: &str) -> Rendered {
    let body_start = frontmatter_end(text);
    let body = &text[body_start..];
    let lines = LineIndex::new(text);

    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_WIKILINKS;

    let mut events: Vec<Event> = Vec::new();
    let mut depth = 0usize;
    // Whether each open link was rewritten by us, so its end is rewritten to match.
    let mut links: Vec<bool> = Vec::new();

    for (event, range) in Parser::new_ext(body, options).into_offset_iter() {
        let line = lines.line_of(body_start + range.start);
        match event {
            Event::Start(tag) => {
                if depth == 0 {
                    events.push(Event::Html(format!("<div class=\"blk\" data-line=\"{line}\">").into()));
                }
                depth += 1;
                match tag {
                    Tag::Link { link_type: LinkType::WikiLink { .. }, dest_url, .. } => {
                        links.push(true);
                        events.push(Event::InlineHtml(
                            format!("<a class=\"wikilink\" href=\"#\" data-wikilink=\"{}\">", attr(&dest_url)).into(),
                        ));
                    }
                    Tag::Link { .. } => {
                        links.push(false);
                        events.push(Event::Start(tag));
                    }
                    // A picture from the vault cannot be drawn under `img-src 'self'`, and a remote one should not be
                    // fetched because a note was opened. It becomes a link to the file, labelled with its alt text.
                    Tag::Image { dest_url, .. } => {
                        events.push(Event::InlineHtml(format!("<a class=\"image\" href=\"{}\">", attr(&dest_url)).into()));
                    }
                    other => events.push(Event::Start(other)),
                }
            }
            Event::End(end) => {
                match end {
                    TagEnd::Link => {
                        if links.pop().unwrap_or(false) {
                            events.push(Event::InlineHtml("</a>".into()));
                        } else {
                            events.push(Event::End(end));
                        }
                    }
                    TagEnd::Image => events.push(Event::InlineHtml("</a>".into())),
                    other => events.push(Event::End(other)),
                }
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    events.push(Event::Html("</div>\n".into()));
                }
            }
            // A box the window can tick: it says which line holds the task, and the click edits that line in the buffer.
            Event::TaskListMarker(done) => events.push(Event::InlineHtml(
                format!("<span class=\"task-box\" role=\"checkbox\" aria-checked=\"{done}\" data-line=\"{line}\"></span>").into(),
            )),
            Event::Text(ref text_val) => {
                if let Some((head, anchor)) = split_trailing_task_anchor(text_val) {
                    if !head.is_empty() {
                        events.push(Event::Text(head.to_string().into()));
                    }
                    events.push(Event::InlineHtml(
                        format!("<span class=\"task-anchor\">{}</span>", attr(anchor)).into(),
                    ));
                } else {
                    events.push(event);
                }
            }
            Event::Rule if depth == 0 => {
                events.push(Event::Html(format!("<div class=\"blk\" data-line=\"{line}\"><hr></div>\n").into()));
            }
            other => events.push(other),
        }
    }

    let mut raw = String::with_capacity(body.len() * 3 / 2);
    pulldown_cmark::html::push_html(&mut raw, events.into_iter());
    Rendered { html: sanitizer().clean(&raw).to_string() }
}

/// Everything the preview draws, and nothing else. Scripts, styles, event handlers, frames, forms and images do not
/// survive; links keep only safe schemes; ids are prefixed so a note cannot clobber the window's own elements.
fn sanitizer() -> ammonia::Builder<'static> {
    let mut builder = ammonia::Builder::default();
    builder
        .rm_tags(["img"])
        .add_tag_attributes("div", ["data-line", "id"])
        .add_tag_attributes("span", ["data-line", "role", "aria-checked"])
        .add_tag_attributes("a", ["data-wikilink"])
        .id_prefix(Some("fn-"))
        .add_allowed_classes("div", ["blk", "footnote-definition"])
        .add_allowed_classes("span", ["task-box", "task-anchor"])
        .add_allowed_classes("a", ["wikilink", "image"])
        .add_allowed_classes("sup", ["footnote-reference", "footnote-definition-label"])
        .link_rel(Some("noopener noreferrer"));
    builder
}

/// Escape for a double-quoted attribute value.
fn attr(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Where the body starts: after a frontmatter block that opens on the first line with a YAML key or comment on the next
/// one, and is closed by a `---` line — the rule OKF editing (`chat::okf::front_matter`) and the editor's parser
/// (`src/lib/frontmatter.ts`) share. An unclosed block, or a rule followed by prose, is rendered as the text it is.
pub fn frontmatter_end(text: &str) -> usize {
    let mut lines = text.split_inclusive('\n');
    let first = match lines.next() {
        Some(line) => line,
        None => return 0,
    };
    if first.trim_end_matches(['\n', '\r']) != "---" || !lines.next().is_some_and(crate::chat::okf::opens_yaml) {
        return 0;
    }
    let mut offset = first.len();
    for line in text[first.len()..].split_inclusive('\n') {
        offset += line.len();
        if line.trim_end_matches(['\n', '\r']).trim_end() == "---" {
            return offset;
        }
    }
    0
}

fn split_trailing_task_anchor(s: &str) -> Option<(&str, &str)> {
    let trimmed = s.trim_end_matches([' ', '\t']);
    let idx = trimmed.rfind(" ^t-")?;
    let suffix = &trimmed[idx + 4..];
    if (4..=12).contains(&suffix.len()) && suffix.chars().all(|c| c.is_ascii_hexdigit()) {
        Some((&trimmed[..idx], &trimmed[idx + 1..]))
    } else {
        None
    }
}

/// Byte offset to 1-based line number.
struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        LineIndex { starts }
    }

    fn line_of(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(i) => i + 1,
            Err(i) => i,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The markup without the line breaks the HTML writer puts between tags, so assertions read as one string.
    fn html(text: &str) -> String {
        render(text).html.replace('\n', "")
    }

    #[test]
    fn okf_markdown_renders_tables_footnotes_tasks_and_strikethrough() {
        let out = html("| a | b |\n|---|---|\n| 1 | 2 |\n\nA claim.[^src]\n\n[^src]: The source\n\n- [ ] open\n- [x] done\n\n~~gone~~\n");
        assert!(out.contains("<table>"), "{out}");
        assert!(out.contains("<td>1</td>"), "{out}");
        assert!(out.contains("class=\"footnote-reference\""), "{out}");
        assert!(out.contains("id=\"fn-src\""), "the definition's id is prefixed: {out}");
        assert!(out.contains("<del>gone</del>"), "{out}");
        assert!(out.contains("aria-checked=\"false\" data-line=\"9\""), "{out}");
        assert!(out.contains("aria-checked=\"true\" data-line=\"10\""), "{out}");
    }

    #[test]
    fn frontmatter_is_not_rendered_and_lines_count_from_the_top_of_the_file() {
        let out = html("---\ntype: Note\ntitle: \"A: b\"\n---\n\n# Heading\n\nText\n");
        assert!(!out.contains("type:"), "{out}");
        assert!(out.contains("<div class=\"blk\" data-line=\"6\"><h1>Heading</h1>"), "{out}");
        assert!(out.contains("<div class=\"blk\" data-line=\"8\"><p>Text</p>"), "{out}");
    }

    #[test]
    fn crlf_notes_map_to_the_same_lines() {
        let out = html("# One\r\n\r\nTwo\r\n");
        assert!(out.contains("data-line=\"1\"><h1>One</h1>"), "{out}");
        assert!(out.contains("data-line=\"3\"><p>Two</p>"), "{out}");
    }

    #[test]
    fn an_unclosed_frontmatter_is_text() {
        assert_eq!(frontmatter_end("---\ntype: x\n"), 0);
        assert_eq!(frontmatter_end("---\r\ntype: x\r\n---\r\nbody"), 19);
        assert_eq!(frontmatter_end("---\n\nProse\n---\n"), 0, "a rule followed by prose is not frontmatter");
        assert!(html("---\n").contains("<hr"), "a lone rule is a rule");
    }

    #[test]
    fn a_note_cannot_run_script_or_load_anything() {
        let out = html("<script>alert(1)</script>\n\n<img src=x onerror=alert(1)>\n\n<a href=\"javascript:alert(1)\" onclick=\"x()\">x</a>\n\n<iframe src=\"https://e.com\"></iframe>\n\n<style>body{}</style>\n");
        for bad in ["<script", "alert(1)</", "<img", "onerror", "javascript:", "onclick", "<iframe", "<style"] {
            assert!(!out.contains(bad), "{bad} survived: {out}");
        }
    }

    #[test]
    fn a_note_cannot_forge_the_previews_own_markup() {
        let out = html("<div id=\"app\" class=\"evil blk\" data-line=\"1\" style=\"position:fixed\">x</div>\n");
        assert!(!out.contains("id=\"app\""), "ids are prefixed: {out}");
        assert!(!out.contains("evil"), "{out}");
        assert!(!out.contains("style="), "{out}");
    }

    #[test]
    fn images_become_links_and_wikilinks_are_marked_for_the_window() {
        let out = html("![a bird](img/kestrel.png)\n\nSee [[Field log|the log]] and [x](other.md).\n");
        assert!(out.contains("<a class=\"image\" href=\"img/kestrel.png\""), "{out}");
        assert!(out.contains(">a bird</a>"), "{out}");
        assert!(out.contains("data-wikilink=\"Field log\""), "{out}");
        assert!(out.contains(">the log</a>"), "{out}");
        assert!(out.contains("href=\"other.md\""), "{out}");
    }

    #[test]
    fn rules_and_nested_blocks_get_one_line_each_at_the_top_level() {
        let out = html("> quote\n> - item\n\n---\n\n```\ncode\n```\n");
        assert!(out.contains("data-line=\"1\"><blockquote>"), "{out}");
        assert!(out.contains("data-line=\"4\"><hr"), "{out}");
        assert!(out.contains("data-line=\"6\"><pre>"), "{out}");
        assert_eq!(out.matches("class=\"blk\"").count(), 3, "{out}");
    }
}
