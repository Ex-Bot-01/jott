//! Converting one note into an Open Knowledge Format (OKF v0.3) concept: what the model is told, what Jott does to its
//! answer before the person is shown it, how the result is checked, and how the person's review is recorded.
//!
//! The spec (<https://github.com/open-knowledge-format/open-knowledge-format/blob/main/SPEC.md>) is about 10,000
//! tokens, and the project's own `okf-generate` skill is a playbook for agents building whole bundles from data
//! catalogs. Most of both (bundles, index and log files, attested computations) has nothing to do with one note, and
//! small models do worse with a long prompt of mostly irrelevant rules. So the model gets the rules that matter for a
//! single concept and one worked example. The skill's rules that need no judgement are kept in code instead: Jott
//! writes `generated` as `<tool>/<model>`; keeps unknown keys and the `verified` history; never lets the model claim a
//! review; resolves `[[wikilinks]]` into standard links relative to the file; and checks the frontmatter the way the
//! skill's validator does (§11.1) without needing Python ([`check`]). The conversion never writes: the person edits
//! and accepts the draft, and only that adds their `verified` event ([`verify`]).

use yaml_rust2::{Yaml, YamlLoader};

/// The instructions for one conversion: the parts of OKF v0.3 that apply to a single concept, and an example.
pub fn system_prompt() -> String {
    "You convert one Markdown note into an Open Knowledge Format (OKF) concept document.\n\
     \n\
     THE FORMAT\n\
     1. The document starts with a frontmatter block: a line `---`, YAML lines, a line `---`. Then the Markdown body.\n\
     2. Frontmatter keys, in this order:\n\
        type: REQUIRED. A short name for the kind of note, for example Meeting Notes, Person, Project, Idea, \
     Decision, Reference, How-To, Task List or Journal.\n\
        title: a display name.\n\
        description: ONE sentence saying what the note is about.\n\
        tags: a list of short lowercase words, written like [meeting, budget].\n\
        status: draft, stable or deprecated. Leave it out if unsure.\n\
     3. Put quotes around a value that contains a colon or looks like a date or a number, for example \
     title: \"Meeting: budget\" or \"2026-12-08\".\n\
     4. Leave every link exactly as written, also [[wikilinks]]. Jott turns them into OKF links.\n\
     5. The body is Markdown. Use # headings to give it structure.\n\
     \n\
     THE RULES\n\
     - Keep every fact, name, date, number, task, link and code block. Write only what the note says.\n\
     - Keep the note's language and its wording. Only add structure.\n\
     - Keep checkboxes `- [ ]` / `- [x]` and task ids like `^t-7f3a` exactly as written.\n\
     - If the note already has frontmatter, keep all of its keys.\n\
     - Do not write `generated` or `verified` keys. Jott adds them.\n\
     - Answer with the document only. No explanation. No ``` around it.\n\
     \n\
     EXAMPLE\n\
     Note:\n\
     Call with Anna 09.11\n\
     talked about [[Data Platform]], she wants a demo next week\n\
     - [ ] send slides ^t-1a2b\n\
     \n\
     Answer:\n\
     ---\n\
     type: Meeting Notes\n\
     title: \"Call with Anna 09.11\"\n\
     description: Call with Anna about the data platform and a demo she wants next week.\n\
     tags: [meeting, data-platform]\n\
     ---\n\
     \n\
     # Call with Anna 09.11\n\
     \n\
     Talked about [[Data Platform]], she wants a demo next week.\n\
     \n\
     ## Tasks\n\
     \n\
     - [ ] send slides ^t-1a2b\n"
        .to_string()
}

pub fn user_message(rel: &str, text: &str) -> String {
    format!("Note `{rel}`:\n{text}\n\nAnswer with the converted document only.")
}

/// Where the note lives, so its `[[wikilinks]]` can be resolved: its own path, and every file in the folder.
#[derive(Debug, Clone, Copy)]
pub struct Within<'a> {
    pub rel: &'a str,
    pub files: &'a [String],
}

/// What is wrong with a document as OKF. `errors` break conformance (§11.1) and block accepting it; `warnings` are
/// worth fixing but leave a conformant document.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Check {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// The model's answer turned into the document the person is shown, or why it cannot be one.
///
/// `original` is the note as it was, so frontmatter keys the model dropped can be put back; `model` and `at` fill
/// in `generated`, so the document says which model wrote it and when. A draft that does not pass [`check`] is still
/// returned: the person can fix it in the review.
pub fn finish(answer: &str, original: &str, model: &str, at: &str, within: Within) -> Result<String, String> {
    let answer = unfenced(answer).replace("\r\n", "\n");
    let Some((front, body)) = front_matter(&answer) else {
        return Err(if answer.trim_start().starts_with("---") {
            "The model's frontmatter is never closed with a line of `---`. Try again, or use a larger model.".to_string()
        } else {
            "The model did not answer with an OKF document: it has no frontmatter. Try again, or use a larger model."
                .to_string()
        });
    };

    // `generated` is written by Jott below. `verified` is the person's to give (`verify`): a model that writes one is
    // claiming a review that did not happen, so its answer never carries one. The original's events come back as
    // history in the loop after this one.
    let mut blocks: Vec<Block> = blocks_of(&front).into_iter().filter(|b| b.key != "generated" && b.key != "verified").collect();
    if let Some((original_front, _)) = front_matter(&original.replace("\r\n", "\n")) {
        for block in blocks_of(&original_front) {
            if !block.key.is_empty() && block.key != "generated" && !blocks.iter().any(|b| b.key == block.key) {
                blocks.push(block);
            }
        }
    }

    let mut out = String::from("---\n");
    for block in &blocks {
        for line in &block.lines {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str(&format!("generated: {{ by: \"jott/{}\", at: \"{at}\" }}\n---\n\n", yaml_escape(model)));
    out.push_str(standard_links(body.trim_start_matches('\n'), within).trim_end());
    out.push('\n');
    Ok(out)
}

/// Checks one concept the way the `okf-generate` skill's validator does for the rules that apply to a single file:
/// the frontmatter is present and closed, parses as a YAML mapping without duplicate keys, and has a non-empty text
/// `type` (§3.2, §4, §11.1); `tags` is a list and `status` one OKF knows; and no `[[wikilink]]` is left in the body,
/// since OKF does not count it as a link (§6.1).
pub fn check(text: &str) -> Check {
    let text = text.replace("\r\n", "\n");
    let mut check = Check::default();
    let Some((front, body)) = front_matter(&text) else {
        check.errors.push(if text.trim_start().starts_with("---") {
            "The frontmatter is never closed with a line of `---`.".to_string()
        } else {
            "There is no frontmatter: an OKF document starts with a line `---`, its keys, and another `---`.".to_string()
        });
        return check;
    };
    match YamlLoader::load_from_str(&front.join("\n")) {
        Err(e) => {
            // The frontmatter starts on the note's second line.
            let line = e.marker().line() + 1;
            let hint = if e.info().contains("mapping values") {
                " Put quotes around a value that contains a colon, for example title: \"Meeting: budget\"."
            } else {
                ""
            };
            check.errors.push(format!("The frontmatter is not valid YAML (line {line} of the note: {}).{hint}", e.info()));
        }
        Ok(docs) => match docs.into_iter().next() {
            Some(Yaml::Hash(map)) => {
                let get = |key: &str| map.get(&Yaml::String(key.to_string()));
                match get("type") {
                    Some(Yaml::String(kind)) if !kind.trim().is_empty() => {}
                    Some(Yaml::String(_)) | Some(Yaml::Null) | None => {
                        check.errors.push("The frontmatter has no `type`, which OKF requires, for example type: Meeting Notes.".to_string())
                    }
                    Some(_) => check.errors.push("`type` must be text, for example type: Meeting Notes.".to_string()),
                }
                if let Some(tags) = get("tags") {
                    if !matches!(tags, Yaml::Array(_) | Yaml::Null) {
                        check.warnings.push("`tags` should be a list such as [meeting, budget]; a single value counts as one tag.".to_string());
                    }
                }
                if let Some(Yaml::String(status)) = get("status") {
                    if !["draft", "stable", "deprecated"].contains(&status.as_str()) {
                        check.warnings.push(format!("`status: {status}` is not one OKF knows (draft, stable, deprecated), so readers do not treat the note as current."));
                    }
                }
            }
            None | Some(Yaml::Null) => check.errors.push("The frontmatter is empty; OKF needs at least a `type`.".to_string()),
            Some(_) => check.errors.push("The frontmatter is not a list of keys and values.".to_string()),
        },
    }
    for link in leftover_wikilinks(&body) {
        check.warnings.push(format!(
            "[[{link}]] is not a link in OKF; it matches more than one file, so write it as [text](path) to say which."
        ));
    }
    check
}

/// The person read the document and accepted it: add a verification event by `human:<reviewer>` at `at`, so an OKF
/// reader counts the note as human-reviewed (OKF v0.3 §5.2–5.3). Earlier events stay as history. Refused when the
/// text, as the person edited it, is no longer an OKF document.
///
/// This is the only place Jott writes `verified`, and the window calls it only from the review's Accept.
pub fn verify(text: &str, reviewer: &str, at: &str) -> Result<String, String> {
    let reviewer = reviewer.trim();
    let reviewer = reviewer.strip_prefix("human:").unwrap_or(reviewer).trim();
    if reviewer.is_empty() {
        return Err("Say who reviewed the note: OKF records the person as human:<name>.".to_string());
    }
    if reviewer.chars().any(char::is_control) || reviewer.chars().count() > 100 {
        return Err("The reviewer's name must be one line of at most 100 characters.".to_string());
    }
    let text = text.replace("\r\n", "\n");
    let problems = check(&text);
    if !problems.errors.is_empty() {
        return Err(format!("Fix this in the new version before accepting it: {}", problems.errors.join(" ")));
    }
    let (front, body) = front_matter(&text).expect("check found the frontmatter");
    let mut blocks = blocks_of(&front);
    let event = format!("{{ by: \"human:{}\", at: \"{at}\" }}", yaml_escape(reviewer));
    match blocks.iter().position(|b| b.key == "verified") {
        Some(i) => blocks[i] = with_event(&blocks[i], &event),
        None => {
            let after = blocks.iter().position(|b| b.key == "generated").map_or(blocks.len(), |g| g + 1);
            blocks.insert(after, Block { key: "verified".to_string(), lines: vec![format!("verified: {event}")] });
        }
    }
    let mut out = String::from("---\n");
    for line in blocks.iter().flat_map(|b| &b.lines) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(&body);
    Ok(out)
}

/// `verified` with one more event, in each shape OKF allows: one bare mapping, a flow list, a block list, or a block
/// mapping. A value OKF does not define (`null`, `~`) holds no event to keep.
fn with_event(block: &Block, event: &str) -> Block {
    let first = block.lines.first().map(String::as_str).unwrap_or("verified:");
    let inline = first.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
    let rest = block.lines.get(1..).unwrap_or(&[]);
    let is_content = |line: &String| {
        let t = line.trim();
        !t.is_empty() && !t.starts_with('#')
    };
    let lines = if !inline.is_empty() && !inline.starts_with('#') {
        if let Some(inner) = inline.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let inner = inner.trim();
            vec![if inner.is_empty() { format!("verified: [{event}]") } else { format!("verified: [{inner}, {event}]") }]
        } else if inline.starts_with('{') {
            vec!["verified:".to_string(), format!("  - {inline}"), format!("  - {event}")]
        } else {
            vec![format!("verified: {event}")]
        }
    } else if !rest.iter().any(is_content) {
        vec![format!("verified: {event}")]
    } else if rest.iter().find(|l| is_content(l)).is_some_and(|l| l.trim_start().starts_with('-')) {
        let item = rest.iter().find(|l| is_content(l)).expect("checked above");
        let indent: String = item.chars().take_while(|c| *c == ' ').collect();
        let mut lines = block.lines.clone();
        let last = lines.iter().rposition(is_content).unwrap_or(0);
        lines.insert(last + 1, format!("{indent}- {event}"));
        lines
    } else {
        // `by:` and `at:` on lines of their own: they become the list's first item.
        let strip = rest.iter().filter(|l| is_content(l)).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
        let mut lines = vec!["verified:".to_string()];
        let mut first_item = true;
        for line in rest {
            if !is_content(line) {
                lines.push(line.clone());
                continue;
            }
            let body = line.get(strip..).unwrap_or(line.trim_start());
            lines.push(if first_item { format!("  - {body}") } else { format!("    {body}") });
            first_item = false;
        }
        lines.push(format!("  - {event}"));
        lines
    };
    Block { key: "verified".to_string(), lines }
}

/// Models put a code fence around the whole answer however they are asked.
fn unfenced(answer: &str) -> String {
    let text = answer.trim();
    let Some(rest) = text.strip_prefix("```").or_else(|| text.strip_prefix("~~~")) else { return text.to_string() };
    let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or("");
    let body = body.trim_end();
    body.strip_suffix("```").or_else(|| body.strip_suffix("~~~")).unwrap_or(body).trim().to_string()
}

/// The frontmatter's lines and the body after it, when the text starts with a closed frontmatter block.
fn front_matter(text: &str) -> Option<(Vec<String>, String)> {
    let rest = text.strip_prefix("---\n")?;
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        let bare = line.trim_end_matches('\n');
        if bare.trim_end() == "---" {
            return Some((lines, rest[offset..].to_string()));
        }
        lines.push(bare.to_string());
    }
    None
}

/// One top-level frontmatter key and every line that belongs to it (a block list, a nested mapping, a comment).
#[derive(Debug, Clone, PartialEq)]
struct Block {
    key: String,
    lines: Vec<String>,
}

fn blocks_of(lines: &[String]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for line in lines {
        let starts_key = !line.starts_with([' ', '\t', '-', '#']) && line.contains(':');
        if starts_key {
            let key = line.split_once(':').map(|(k, _)| k.trim().trim_matches(['"', '\'']).to_string()).unwrap_or_default();
            out.push(Block { key, lines: vec![line.clone()] });
        } else if let Some(last) = out.last_mut() {
            last.lines.push(line.clone());
        } else if !line.trim().is_empty() {
            out.push(Block { key: String::new(), lines: vec![line.clone()] });
        }
    }
    out
}

fn yaml_escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `[[Target]]`, `[[Target|label]]`, `[[Target#Heading]]` and `![[image.png]]` as standard Markdown links, outside
/// code, since OKF only counts `[text](target)` as a link. A wikilink names a file anywhere in the folder, so it is
/// resolved against `within.files` and written relative to the note, percent-encoded, as the `okf-generate` skill asks.
/// A target that matches several files is left as written, for the person to choose ([`check`] says so); one that
/// matches none is linked where a new note of that name would go, since OKF accepts links to notes not yet written.
pub fn standard_links(body: &str, within: Within) -> String {
    let mut out = String::with_capacity(body.len());
    for (line, code) in lines_outside_code(body) {
        if code || !line.contains("[[") {
            out.push_str(line);
            continue;
        }
        // Odd pieces between backticks are inline code and stay as written.
        for (i, piece) in line.split('`').enumerate() {
            if i > 0 {
                out.push('`');
            }
            out.push_str(&if i % 2 == 0 { links_in(piece, within) } else { piece.to_string() });
        }
    }
    out
}

/// Each line with whether it sits inside a fenced code block (the fence lines count as code).
fn lines_outside_code(body: &str) -> Vec<(&str, bool)> {
    let mut in_fence = false;
    body.split_inclusive('\n')
        .map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                in_fence = !in_fence;
                return (line, true);
            }
            (line, in_fence)
        })
        .collect()
}

/// The `[[…]]` still in a body, outside code.
fn leftover_wikilinks(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (line, code) in lines_outside_code(body) {
        if code {
            continue;
        }
        for piece in line.split('`').step_by(2) {
            let mut rest = piece;
            while let Some(start) = rest.find("[[") {
                let Some(len) = rest[start + 2..].find("]]") else { break };
                found.push(rest[start + 2..start + 2 + len].to_string());
                rest = &rest[start + 4 + len..];
            }
        }
    }
    found
}

fn links_in(text: &str, within: Within) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("[[") {
        let Some(len) = rest[start + 2..].find("]]") else { break };
        let inner = &rest[start + 2..start + 2 + len];
        let whole = &rest[start..start + 4 + len];
        out.push_str(&rest[..start]);
        let (target, label) = match inner.split_once('|') {
            Some((target, label)) => (target.trim(), label.trim()),
            None => (inner.trim(), inner.trim()),
        };
        let (path, heading) = target.split_once('#').unwrap_or((target, ""));
        let anchor = if heading.trim().is_empty() { String::new() } else { format!("#{}", heading_anchor(heading)) };
        let resolved = if path.trim().is_empty() { Some(String::new()) } else { resolve(path.trim(), within) };
        match resolved {
            _ if inner.trim().is_empty() || inner.contains('[') => out.push_str(whole),
            None => out.push_str(whole),
            Some(file) if file.is_empty() => out.push_str(&format!("[{label}]({anchor})")),
            Some(file) => out.push_str(&format!("[{label}]({}{anchor})", relative(within.rel, &file))),
        }
        rest = &rest[start + 4 + len..];
    }
    out.push_str(rest);
    out
}

/// The file a wikilink names, as a path from the top of the folder: an exact path first, then the one file whose path
/// ends with the name, preferring the note's own folder. `None` when several match and none is closer.
fn resolve(target: &str, within: Within) -> Option<String> {
    let target = target.trim_start_matches("./").trim_start_matches('/');
    let wanted = if has_file_extension(target) { target.to_string() } else { format!("{target}.md") };
    let lower = wanted.to_lowercase();
    if let Some(file) = within.files.iter().find(|f| f.to_lowercase() == lower) {
        return Some(file.clone());
    }
    let suffix = format!("/{lower}");
    let matches: Vec<&String> = within.files.iter().filter(|f| f.to_lowercase().ends_with(&suffix)).collect();
    match matches.as_slice() {
        [] => Some(wanted),
        [only] => Some((*only).clone()),
        several => {
            let here = folder_of(within.rel);
            let near: Vec<&&String> = several.iter().filter(|f| folder_of(f) == here).collect();
            (near.len() == 1).then(|| (*near[0]).clone())
        }
    }
}

fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `to` as a link from the note at `from`, both paths from the top of the folder.
fn relative(from: &str, to: &str) -> String {
    let from_dirs: Vec<&str> = folder_of(from).split('/').filter(|s| !s.is_empty()).collect();
    let to_parts: Vec<&str> = to.split('/').collect();
    let shared = from_dirs.iter().zip(&to_parts[..to_parts.len() - 1]).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<String> = vec!["..".to_string(); from_dirs.len() - shared];
    parts.extend(to_parts[shared..].iter().map(|p| percent_encode(p)));
    parts.join("/")
}
/// A name ending in a real file extension keeps it; `Meeting 09.11` is a note whose name has a dot in it.
fn has_file_extension(path: &str) -> bool {
    const KNOWN: [&str; 14] = ["md", "markdown", "txt", "png", "jpg", "jpeg", "gif", "svg", "webp", "pdf", "csv", "json", "html", "canvas"];
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').is_some_and(|(_, ext)| KNOWN.contains(&ext.to_ascii_lowercase().as_str()))
}

fn percent_encode(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            other => out.push(other),
        }
    }
    out
}

/// The anchor most Markdown renderers give a heading: lower case, spaces as hyphens.
fn heading_anchor(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|c| if c.is_whitespace() { Some('-') } else if c.is_alphanumeric() || c == '-' || c == '_' { Some(c) } else { None })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-12-08T10:00:00Z";

    fn here() -> Within<'static> {
        Within { rel: "note.md", files: &[] }
    }

    #[test]
    fn a_fenced_answer_is_unwrapped_and_jott_writes_generated_itself() {
        let fenced = "```markdown\n---\ntype: Meeting Notes\ntitle: Weekly\ngenerated: { by: me, at: never }\n---\n\n# Weekly\n```";
        assert_eq!(
            finish(fenced, "Weekly", "qwen3-4b", AT, here()).unwrap(),
            "---\ntype: Meeting Notes\ntitle: Weekly\ngenerated: { by: \"jott/qwen3-4b\", at: \"2026-12-08T10:00:00Z\" }\n---\n\n# Weekly\n"
        );
    }

    #[test]
    fn an_answer_without_frontmatter_is_refused_and_a_fixable_one_is_kept_for_the_review() {
        assert!(finish("# Just a heading", "", "m", AT, here()).unwrap_err().contains("no frontmatter"));
        assert!(finish("---\ntype: Idea\nbody without a closing line", "", "m", AT, here()).unwrap_err().contains("never closed"));
        let no_type = finish("---\ntitle: x\n---\nbody", "", "m", AT, here()).unwrap();
        assert!(check(&no_type).errors[0].contains("no `type`"), "the person can add one in the review");
    }

    #[test]
    fn frontmatter_keys_the_model_dropped_come_back_with_their_nested_lines() {
        let original = "---\ntags: [walk]\naliases:\n  - birding\nx-mine: kept\n---\nBody\n";
        let answer = "---\ntype: Journal\ntags: [walk, birds]\n---\nBody\n";
        let done = finish(answer, original, "m", AT, here()).unwrap();
        assert!(done.contains("tags: [walk, birds]\n"), "the model's value wins where it wrote one: {done}");
        assert!(done.contains("aliases:\n  - birding\nx-mine: kept\n"), "{done}");
        assert_eq!(done.matches("tags:").count(), 1);
    }

    #[test]
    fn wikilinks_are_resolved_in_the_folder_and_written_relative_to_the_note() {
        let files: Vec<String> = ["projects/Data Platform.md", "ideas/garden.md", "Plan.md", "assets/photo.png", "a/Dup.md", "b/Dup.md"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let within = Within { rel: "work/notes.md", files: &files };
        let body = "See [[Data Platform]] and [[ideas/garden|the garden]], [[Plan#Next Steps]], ![[photo.png]], \
                    [[Meeting 09.11]], [[#Top]], [[Dup]] but not `[[code]]`.\n```\n[[fenced]]\n```\n";
        let done = standard_links(body, within);
        assert_eq!(
            done,
            "See [Data Platform](../projects/Data%20Platform.md) and [the garden](../ideas/garden.md), \
             [Plan#Next Steps](../Plan.md#next-steps), ![photo.png](../assets/photo.png), \
             [Meeting 09.11](../Meeting%2009.11.md), [#Top](#top), [[Dup]] but not `[[code]]`.\n```\n[[fenced]]\n```\n"
        );
        assert_eq!(leftover_wikilinks(&done), ["Dup"], "only the ambiguous one is left, and only outside code");
        let nearby = Within { rel: "b/x.md", files: &files };
        assert_eq!(standard_links("[[Dup]]", nearby), "[Dup](Dup.md)", "the note's own folder settles a tie");
    }

    #[test]
    fn the_prompt_is_short_and_carries_an_example() {
        let prompt = system_prompt();
        assert!(prompt.contains("type: REQUIRED") && prompt.contains("EXAMPLE"));
        assert!(prompt.len() < 4_000, "small models need the room for the note: {} bytes", prompt.len());
    }

    #[test]
    fn the_check_catches_what_small_models_get_wrong() {
        let unquoted = check("---\ntype: Meeting Notes\ntitle: Meeting: Budget\n---\nBody\n");
        assert_eq!(unquoted.errors.len(), 1, "{unquoted:?}");
        assert!(unquoted.errors[0].contains("line 3 of the note"), "{unquoted:?}");
        assert!(unquoted.errors[0].contains("title: \"Meeting: budget\""), "{unquoted:?}");
        assert!(check("---\ntype: Idea\ntype: Person\n---\n").errors[0].contains("duplicated key"));
        assert!(check("---\ntype: [a]\n---\n").errors[0].contains("must be text"));
        assert!(check("---\n- a\n---\n").errors[0].contains("not a list of keys"));
        let loose = check("---\ntype: Idea\ntags: meeting, budget\nstatus: done\n---\n[[Dup]]\n");
        assert!(loose.errors.is_empty(), "{loose:?}");
        assert_eq!(loose.warnings.len(), 3, "{loose:?}");
        assert_eq!(check("---\ntype: Idea\ntags: [a, b]\n---\nBody\n"), Check::default());
    }

    #[test]
    fn a_model_cannot_claim_a_review_and_the_originals_reviews_stay_as_history() {
        let original = "---\nverified: { by: \"human:anna\", at: \"2026-01-01\" }\n---\nOld text\n";
        let answer = "---\ntype: Idea\nverified: { by: \"human:somebody\", at: \"2030-01-01\" }\n---\nNew text\n";
        let done = finish(answer, original, "m", AT, here()).unwrap();
        assert!(!done.contains("human:somebody"), "{done}");
        assert!(done.contains("verified: { by: \"human:anna\", at: \"2026-01-01\" }"), "{done}");
    }

    #[test]
    fn accepting_adds_the_persons_review_after_generated() {
        let draft = finish("---\ntype: Idea\n---\nBody", "", "m", AT, here()).unwrap();
        let accepted = verify(&draft, " human:Christian Rute ", "2026-12-08T12:00:00Z").unwrap();
        assert_eq!(
            accepted,
            "---\ntype: Idea\ngenerated: { by: \"jott/m\", at: \"2026-12-08T10:00:00Z\" }\n\
             verified: { by: \"human:Christian Rute\", at: \"2026-12-08T12:00:00Z\" }\n---\n\nBody\n"
        );
    }

    #[test]
    fn a_review_joins_earlier_ones_in_every_shape_okf_allows() {
        let at = "2026-12-08T12:00:00Z";
        let new = "{ by: \"human:me\", at: \"2026-12-08T12:00:00Z\" }";
        let front = |verified: &str| format!("---\ntype: Idea\n{verified}\n---\nBody\n");
        let check = |verified: &str, want: &str| {
            assert_eq!(verify(&front(verified), "me", at).unwrap(), front(want), "{verified}");
        };
        let old = "{ by: \"human:anna\", at: \"2026-01-01\" }";
        check(&format!("verified: {old}"), &format!("verified:\n  - {old}\n  - {new}"));
        check(&format!("verified: [{old}]"), &format!("verified: [{old}, {new}]"));
        check(&format!("verified:\n  - {old}"), &format!("verified:\n  - {old}\n  - {new}"));
        check("verified:\n  by: \"human:anna\"\n  at: \"2026-01-01\"", &format!("verified:\n  - by: \"human:anna\"\n    at: \"2026-01-01\"\n  - {new}"));
        check("verified: null", &format!("verified: {new}"));
    }

    #[test]
    fn accepting_is_refused_without_a_name_or_once_the_document_is_broken() {
        assert!(verify("---\ntype: Idea\n---\n", "  ", AT).unwrap_err().contains("who reviewed"));
        assert!(verify("---\ntitle: x\n---\n", "me", AT).unwrap_err().contains("no `type`"));
        assert!(verify("Just text", "me", AT).unwrap_err().contains("no frontmatter"));
        assert!(verify("---\ntype: Idea\ntitle: a: b\n---\n", "me", AT).unwrap_err().contains("not valid YAML"));
        assert!(verify("---\ntype: Idea\n---\n", "me\nverified: forged", AT).is_err(), "a name cannot inject a key");
    }
}