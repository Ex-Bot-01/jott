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

/// Context from the target OKF bundle so single-note conversion can cluster into subfolders or merge into an existing
/// concept.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteContext {
    pub bundle: String,
    pub folders: Vec<String>,
    pub types: Vec<String>,
    /// Existing concepts in the bundle, formatted as `path — title (type): description`.
    pub catalog: Vec<String>,
    /// Up to 3 closely related existing concepts `(bundle_path_with_md, full_or_excerpt_text)`.
    pub related: Vec<(String, String)>,
}

/// The result of converting one note with bundle routing enabled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutedFinish {
    pub text: String,
    /// Path inside `bundle`, always ending in `.md`, e.g. `meetings/call-with-anna.md`.
    pub suggested_path: String,
    /// True when `suggested_path` names an existing concept in `bundle` other than the source note itself.
    pub merges_existing: bool,
}

pub fn routed_system_prompt() -> String {
    "You convert one Markdown note into an Open Knowledge Format (OKF) concept document and place it in a topic folder of an OKF bundle.\n\
     \n\
     THE FORMAT\n\
     1. The document starts with a frontmatter block: a line `---`, YAML lines, a line `---`. Then the Markdown body.\n\
     2. Frontmatter keys, in this order:\n\
        path: REQUIRED. Where this concept belongs inside the bundle, as `<topic-folder>/<slug>.md` in lowercase with hyphens \
     (for example `meetings/call-with-anna.md` or `projects/data-platform.md`). Reuse an existing bundle folder when one fits; \
     never use `index.md`, `log.md`, or `references/`. If the note is clearly an update to one of the Related existing concepts \
     shown in the prompt, set `path` to that existing concept's exact path and merge both documents cleanly.\n\
        type: REQUIRED. A short name for the kind of note, reusing an existing bundle type when it fits (for example \
     Meeting Notes, Person, Project, Idea, Decision, Reference, How-To, Task List or Journal).\n\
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
     - Keep every fact, name, date, number, task, link and code block. Write only what the note (and, when merging, the existing concept) says.\n\
     - When merging into an existing concept, preserve every fact, section, task and link from BOTH the existing concept and the new note.\n\
     - Keep the note's language and its wording. Only add structure.\n\
     - Keep checkboxes `- [ ]` / `- [x]` and task ids like `^t-7f3a` exactly as written.\n\
     - Do not write `generated` or `verified` keys. Jott adds them.\n\
     - Answer with the document only. No explanation. No ``` around it.\n"
        .to_string()
}

pub fn routed_user_message(rel: &str, text: &str, ctx: &RouteContext) -> String {
    let mut msg = format!("Target OKF bundle: `{}/`\n", ctx.bundle);
    if !ctx.folders.is_empty() {
        msg.push_str(&format!("Existing folders in bundle (reuse when fitting): {}\n", ctx.folders.join(", ")));
    }
    if !ctx.types.is_empty() {
        msg.push_str(&format!("Types already used in bundle: {}\n", ctx.types.join(", ")));
    }
    if !ctx.catalog.is_empty() {
        let shown: Vec<&str> = ctx.catalog.iter().take(60).map(String::as_str).collect();
        msg.push_str("Existing concepts in bundle:\n");
        for item in shown {
            msg.push_str(&format!("- {item}\n"));
        }
    }
    if !ctx.related.is_empty() {
        msg.push_str("\nRelated existing concepts (reuse an exact `path` ONLY if this note belongs inside that same concept):\n");
        for (path, excerpt) in &ctx.related {
            msg.push_str(&format!("--- EXISTING `{path}` ---\n{excerpt}\n--- END EXISTING `{path}` ---\n"));
        }
    }
    msg.push_str(&format!("\nNote `{rel}`:\n{text}\n\nAnswer with the converted document only (including `path:` in frontmatter)."));
    msg
}

/// How much of a note the model reads to suggest its fields: the fields describe the whole note, but the beginning
/// says what it is, and a long note need not leave the machine for four lines of YAML.
pub const SUGGEST_CHARS: usize = 8_000;

/// The instructions for suggesting a note's OKF fields. The model writes four YAML lines; the note is never rewritten.
pub fn suggest_prompt(types: &[String]) -> String {
    let known = if types.is_empty() {
        String::new()
    } else {
        format!("Types already used in this knowledge base (reuse one when it fits): {}.\n", types.join(", "))
    };
    format!(
        "You suggest Open Knowledge Format (OKF) fields for one Markdown note. Do not rewrite the note.\n\
         Answer with exactly these YAML lines and nothing else:\n\
         type: a short name for the kind of note, for example Meeting Notes, Person, Project, Idea, Decision, \
         Reference, How-To, Task List or Journal\n\
         title: \"a display name\"\n\
         description: \"ONE sentence saying what the note is about\"\n\
         tags: [short, lowercase, words]\n\
         {known}\
         Write in the note's language. Use only what the note says."
    )
}

pub fn suggest_message(rel: &str, text: &str) -> String {
    let cut = text.char_indices().nth(SUGGEST_CHARS).map(|(i, _)| i);
    match cut {
        Some(at) => format!("Note `{rel}` (its beginning):\n{}\n\nAnswer with the four YAML lines only.", &text[..at]),
        None => format!("Note `{rel}`:\n{text}\n\nAnswer with the four YAML lines only."),
    }
}

/// What the model suggests for the make form. The person sees it in the form and changes what is wrong.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Suggestion {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
}

/// The model's four lines as fields. Lenient with what models add around them (a fence, `---` lines, prose), since
/// the person reviews every value before anything is written.
pub fn parse_suggestion(answer: &str) -> Result<Suggestion, String> {
    let text = unfenced(answer).replace("\r\n", "\n");
    let lines: Vec<&str> = text
        .lines()
        .filter(|l| l.trim() != "---")
        .filter(|l| ["type:", "title:", "description:", "tags:"].iter().any(|k| l.trim_start().to_lowercase().starts_with(k)))
        .map(str::trim)
        .collect();
    let mut out = Suggestion::default();
    let text_of = |y: &Yaml| match y {
        Yaml::String(s) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
        Yaml::Integer(i) => Some(i.to_string()),
        Yaml::Real(r) => Some(r.clone()),
        _ => None,
    };
    for line in lines {
        let (key, raw) = line.split_once(':').expect("filtered on a colon");
        let key = key.trim().to_lowercase();
        let parsed = YamlLoader::load_from_str(&format!("v: {}", raw.trim())).ok().and_then(|d| d.into_iter().next());
        let value = parsed.as_ref().and_then(|d| match d {
            Yaml::Hash(map) => map.get(&Yaml::String("v".into())).cloned(),
            _ => None,
        });
        // A value YAML cannot read (an unquoted colon) is still what the model meant.
        let plain = || Some(raw.trim().trim_matches(['"', '\'']).to_string()).filter(|s| !s.is_empty());
        match key.as_str() {
            "tags" => {
                out.tags = match value {
                    Some(Yaml::Array(items)) => items.iter().filter_map(text_of).collect(),
                    Some(other) => text_of(&other).into_iter().collect(),
                    None => plain().map(|p| p.trim_matches(['[', ']']).split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()).unwrap_or_default(),
                };
                out.tags = out.tags.iter().map(|t| t.trim_start_matches('#').to_lowercase()).filter(|t| !t.is_empty()).collect();
            }
            "type" => out.kind = value.as_ref().and_then(text_of).or_else(plain),
            "title" => out.title = value.as_ref().and_then(text_of).or_else(plain),
            _ => out.description = value.as_ref().and_then(text_of).or_else(plain),
        }
    }
    if out.kind.is_none() {
        return Err("The model did not suggest a type. Fill the fields in yourself, or try again.".to_string());
    }
    Ok(out)
}

/// Where the note lives, so its `[[wikilinks]]` can be resolved: its own path, and every file in the folder.
#[derive(Debug, Clone, Copy)]
pub struct Within<'a> {
    pub rel: &'a str,
    pub files: &'a [String],
}

/// What is wrong with a document as OKF. `errors` break conformance (§11.1) and block accepting it; `warnings` are
/// worth fixing but leave a conformant document.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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

/// Like [`finish`], but extracts the model's `path:` routing line (stripping it from the OKF frontmatter), normalises
/// the destination subfolder path inside `bundle`, preserves frontmatter/verification history when merging into an
/// existing concept, and resolves `[[wikilinks]]` relative to `<bundle>/<suggested_path>`.
#[allow(clippy::too_many_arguments)]
pub fn routed_finish(
    answer: &str,
    original: &str,
    model: &str,
    at: &str,
    note_rel: &str,
    bundle: &str,
    existing_concepts: &std::collections::HashMap<String, String>,
    files: &[String],
) -> Result<RoutedFinish, String> {
    let answer = unfenced(answer).replace("\r\n", "\n");
    let Some((front, body)) = front_matter(&answer) else {
        return Err(if answer.trim_start().starts_with("---") {
            "The model's frontmatter is never closed with a line of `---`. Try again, or use a larger model.".to_string()
        } else {
            "The model did not answer with an OKF document: it has no frontmatter. Try again, or use a larger model."
                .to_string()
        });
    };

    let all_blocks = blocks_of(&front);
    let raw_path = block_scalar(&all_blocks, "path");
    let kind = block_scalar(&all_blocks, "type");

    let bundle_clean = bundle.trim_matches('/');
    let suggested_path = resolve_suggested_path(
        raw_path.as_deref(),
        kind.as_deref(),
        note_rel,
        bundle_clean,
        existing_concepts,
    );

    let target_rel = if bundle_clean.is_empty() {
        suggested_path.clone()
    } else {
        format!("{bundle_clean}/{suggested_path}")
    };
    let existing_target = existing_concepts
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&suggested_path))
        .map(|(_, v)| v.as_str());
    let merges_existing = existing_target.is_some() && !target_rel.eq_ignore_ascii_case(note_rel);

    let mut blocks: Vec<Block> = all_blocks
        .into_iter()
        .filter(|b| b.key != "path" && b.key != "generated" && b.key != "verified")
        .collect();

    if let Some(target_text) = existing_target.filter(|_| merges_existing) {
        if let Some((target_front, _)) = front_matter(&target_text.replace("\r\n", "\n")) {
            for block in blocks_of(&target_front) {
                if !block.key.is_empty() && block.key != "generated" && !blocks.iter().any(|b| b.key == block.key) {
                    blocks.push(block);
                }
            }
        }
    }
    if let Some((original_front, _)) = front_matter(&original.replace("\r\n", "\n")) {
        for block in blocks_of(&original_front) {
            // Keep custom keys from the original note; skip `date` on daily scratch notes unless already present when
            // merging, because OKF uses `x-*` for custom keys (§4.1).
            if !block.key.is_empty()
                && block.key != "generated"
                && (!merges_existing || block.key != "verified")
                && !blocks.iter().any(|b| b.key == block.key)
            {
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
    out.push_str(standard_links(body.trim_start_matches('\n'), Within { rel: &target_rel, files }).trim_end());
    out.push('\n');

    Ok(RoutedFinish {
        text: out,
        suggested_path,
        merges_existing,
    })
}

fn block_scalar(blocks: &[Block], key: &str) -> Option<String> {
    let block = blocks.iter().find(|b| b.key == key)?;
    let first = block.lines.first()?;
    let (_, raw) = first.split_once(':')?;
    let trimmed = raw.trim().trim_matches(['"', '\'']).trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn resolve_suggested_path(
    raw_path: Option<&str>,
    kind: Option<&str>,
    note_rel: &str,
    bundle: &str,
    existing_concepts: &std::collections::HashMap<String, String>,
) -> String {
    if let Some(raw) = raw_path {
        let mut candidate = raw.replace('\\', "/").trim().trim_matches('/').to_string();
        if !bundle.is_empty() {
            if let Some(stripped) = candidate.strip_prefix(&format!("{bundle}/")) {
                candidate = stripped.to_string();
            }
        }
        let with_md = if candidate.to_ascii_lowercase().ends_with(".md") {
            candidate
        } else {
            format!("{candidate}.md")
        };
        if let Some((exact, _)) = existing_concepts.iter().find(|(k, _)| k.eq_ignore_ascii_case(&with_md)) {
            return exact.clone();
        }
        if let Some(cleaned) = sanitize_concept_subpath(&with_md, kind) {
            return cleaned;
        }
    }

    if !bundle.is_empty() {
        let prefix = format!("{bundle}/");
        if let Some(inside) = note_rel.replace('\\', "/").strip_prefix(&prefix) {
            if let Some(cleaned) = sanitize_concept_subpath(inside, kind) {
                return cleaned;
            }
        }
    }

    let file_name = note_rel.rsplit(['/', '\\']).next().unwrap_or("note.md");
    let stem = file_name
        .strip_suffix(".md")
        .or_else(|| file_name.strip_suffix(".MD"))
        .unwrap_or(file_name);
    let mut slug = slug_segment(stem);
    if slug.is_empty() || slug == "index" || slug == "log" {
        slug = "note".to_string();
    }
    format!("{}/{slug}.md", folder_for_type(kind))
}

/// Ensures a bundle-relative concept path uses safe lowercase hyphenated segments inside at least one topic folder and
/// never touches `index.md`, `log.md`, or `references/`.
pub fn sanitize_concept_subpath(raw: &str, fallback_kind: Option<&str>) -> Option<String> {
    let normal = raw.replace('\\', "/");
    let without_ext = normal
        .trim()
        .trim_matches('/')
        .strip_suffix(".md")
        .or_else(|| normal.trim().trim_matches('/').strip_suffix(".MD"))
        .unwrap_or_else(|| normal.trim().trim_matches('/'));
    let mut parts: Vec<String> = without_ext
        .split('/')
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .map(slug_segment)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    if parts.first().is_some_and(|p| p == "references") {
        parts.remove(0);
    }
    if parts.is_empty() {
        return None;
    }
    let last = parts.last_mut().expect("non-empty");
    if last == "index" || last == "log" {
        *last = format!("{last}-note");
    }
    if parts.len() == 1 {
        parts.insert(0, folder_for_type(fallback_kind).to_string());
    }
    Some(format!("{}.md", parts.join("/")))
}

pub fn folder_for_type(kind: Option<&str>) -> &'static str {
    let lower = kind.unwrap_or("").trim().to_ascii_lowercase();
    if lower.contains("meeting") || lower.contains("call") {
        "meetings"
    } else if lower.contains("project") || lower.contains("epic") || lower.contains("initiative") {
        "projects"
    } else if lower.contains("person") || lower.contains("people") || lower.contains("contact") || lower.contains("team") {
        "people"
    } else if lower.contains("decision") || lower.contains("adr") || lower.contains("rfc") {
        "decisions"
    } else if lower.contains("policy") || lower.contains("rule") || lower.contains("standard") {
        "policies"
    } else if lower.contains("how-to") || lower.contains("howto") || lower.contains("guide") || lower.contains("playbook") || lower.contains("runbook") {
        "guides"
    } else if lower.contains("idea") || lower.contains("brainstorm") {
        "ideas"
    } else if lower.contains("task") || lower.contains("todo") {
        "tasks"
    } else if lower.contains("journal") || lower.contains("daily") || lower.contains("log") {
        "journal"
    } else if lower.contains("reference") || lower.contains("metric") || lower.contains("term") || lower.contains("system") {
        "reference"
    } else {
        "notes"
    }
}

pub fn slug_segment(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
        } else if matches!(ch, 'ä' | 'Ä') {
            out.push_str("ae");
        } else if matches!(ch, 'ö' | 'Ö') {
            out.push_str("oe");
        } else if matches!(ch, 'ü' | 'Ü') {
            out.push_str("ue");
        } else if ch == 'ß' {
            out.push_str("ss");
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(64).collect::<String>().trim_matches('-').to_string()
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
            "[[{link}]] is not a link in OKF. Convert the wikilinks, or write it as [text](path)."
        ));
    }
    check
}

/// The person's answer to a review: the text they accepted, checked, with their review recorded only when they said
/// so (`reviewer`), and in the line endings the original note had. Comparing the new version with the original is not
/// the same claim as confirming the content is right, so recording a review is a separate choice.
pub fn accept(text: &str, original: &str, reviewer: Option<&str>, at: &str) -> Result<String, String> {
    let text = text.replace("\r\n", "\n");
    let accepted = match reviewer.map(str::trim).filter(|r| !r.is_empty()) {
        Some(reviewer) => verify(&text, reviewer, at)?,
        None => {
            let problems = check(&text);
            if !problems.errors.is_empty() {
                return Err(format!("Fix this in the new version before accepting it: {}", problems.errors.join(" ")));
            }
            text
        }
    };
    Ok(if original.contains("\r\n") { accepted.replace('\n', "\r\n") } else { accepted })
}

/// A `[[wikilink]]` that names several files, so the person has to say which one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Ambiguous {
    pub link: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Converted {
    pub text: String,
    /// How many wikilinks became standard links.
    pub converted: usize,
    pub ambiguous: Vec<Ambiguous>,
}

/// The note's `[[wikilinks]]` as standard links, the way [`finish`] writes them, without a model: only the body
/// changes, only at the links, and the line endings stay as they were.
pub fn convert_wikilinks(text: &str, within: Within) -> Converted {
    let crlf = text.contains("\r\n");
    let normal = text.replace("\r\n", "\n");
    let (head, body) = match front_matter(&normal).filter(|(front, _)| front.first().is_some_and(|l| opens_yaml(l))) {
        Some((_, body)) => (normal[..normal.len() - body.len()].to_string(), body),
        None => (String::new(), normal.clone()),
    };
    let before = leftover_wikilinks(&body).len();
    let linked = standard_links(&body, within);
    let left = leftover_wikilinks(&linked);
    let mut ambiguous: Vec<Ambiguous> = Vec::new();
    for link in &left {
        if !ambiguous.iter().any(|a| &a.link == link) {
            ambiguous.push(Ambiguous { link: link.clone(), files: candidates(link, within) });
        }
    }
    let out = format!("{head}{linked}");
    Converted {
        text: if crlf { out.replace('\n', "\r\n") } else { out },
        converted: before.saturating_sub(left.len()),
        ambiguous,
    }
}

/// Every file a wikilink's target could mean.
fn candidates(link: &str, within: Within) -> Vec<String> {
    let target = link.split_once('|').map_or(link, |(t, _)| t).trim();
    let path = target.split_once('#').map_or(target, |(p, _)| p).trim().trim_start_matches("./").trim_start_matches('/');
    let wanted = if has_file_extension(path) { path.to_string() } else { format!("{path}.md") };
    let suffix = format!("/{}", wanted.to_lowercase());
    within.files.iter().filter(|f| f.to_lowercase().ends_with(&suffix) || f.to_lowercase() == wanted.to_lowercase()).cloned().collect()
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
    let crlf = text.contains("\r\n");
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
    Ok(if crlf { out.replace('\n', "\r\n") } else { out })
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

/// The frontmatter's lines and the body after it, when the text starts with a closed frontmatter block. Lenient on
/// purpose: [`check`] reports what is wrong inside a block that is malformed. Code that edits or shows a person's note
/// also asks [`opens_yaml`] first, the rule the renderer and the editor share, so a note that opens with a horizontal
/// rule is never taken for frontmatter there.
pub(crate) fn front_matter(text: &str) -> Option<(Vec<String>, String)> {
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

/// The first line of a frontmatter block: `key:` as YAML writes a mapping key, or a `#` comment.
pub fn opens_yaml(line: &str) -> bool {
    let line = line.trim_end_matches(['\n', '\r']);
    if line.starts_with('#') {
        return true;
    }
    let starts = line.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '_' | '"' | '\''));
    starts && line.split_once(':').is_some_and(|(_, rest)| rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// One top-level frontmatter key and every line that belongs to it (a block list, a nested mapping, a comment).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    pub(crate) key: String,
    pub(crate) lines: Vec<String>,
}

pub(crate) fn blocks_of(lines: &[String]) -> Vec<Block> {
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

pub(crate) fn yaml_escape(text: &str) -> String {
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

    #[test]
    fn accepting_keeps_the_originals_line_endings_and_records_a_review_only_when_asked() {
        let draft = "---\ntype: Idea\n---\n\nBody\n";
        assert_eq!(accept(draft, "Body\r\n", None, AT).unwrap(), "---\r\ntype: Idea\r\n---\r\n\r\nBody\r\n");
        assert_eq!(accept(draft, "Body\n", Some("  "), AT).unwrap(), draft, "an empty name is no review");
        let reviewed = accept(draft, "Body\r\n", Some("ana"), AT).unwrap();
        assert!(reviewed.contains("verified: { by: \"human:ana\", at: \"2026-12-08T10:00:00Z\" }\r\n"), "{reviewed:?}");
        assert!(!reviewed.replace("\r\n", "").contains('\n'), "{reviewed:?}");
        assert!(accept("---\ntitle: x\n---\n", "", None, AT).unwrap_err().contains("no `type`"));
        assert_eq!(verify("---\r\ntype: Idea\r\n---\r\nBody\r\n", "ana", AT).unwrap().matches("\r\n").count(), 5);
    }

    #[test]
    fn converting_wikilinks_changes_only_the_links_and_names_the_files_an_ambiguous_one_could_mean() {
        let files: Vec<String> = ["projects/Data Platform.md", "a/Dup.md", "b/Dup.md"].iter().map(|s| s.to_string()).collect();
        let within = Within { rel: "notes/call.md", files: &files };
        let note = "---\r\ntitle: \"[[not a link]]\"\r\n---\r\ntalked about [[Data Platform]] and [[Dup]]\r\n";
        let done = convert_wikilinks(note, within);
        assert_eq!(done.text, "---\r\ntitle: \"[[not a link]]\"\r\n---\r\ntalked about [Data Platform](../projects/Data%20Platform.md) and [[Dup]]\r\n");
        assert_eq!(done.converted, 1);
        assert_eq!(done.ambiguous, [Ambiguous { link: "Dup".into(), files: vec!["a/Dup.md".into(), "b/Dup.md".into()] }]);
        assert_eq!(convert_wikilinks("no links\n", within).converted, 0);
        assert!(check("---\ntype: Idea\n---\n[[Dup]]\n").warnings[0].contains("Convert the wikilinks"));
    }

    #[test]
    fn a_suggestion_is_read_from_what_models_actually_answer() {
        let answer = "```yaml\n---\ntype: Meeting Notes\ntitle: Call: Anna\ndescription: \"A call with Anna about the demo.\"\ntags: [Meeting, #demo]\n---\n```\nHope this helps!";
        let s = parse_suggestion(answer).unwrap();
        assert_eq!(s.kind.as_deref(), Some("Meeting Notes"));
        assert_eq!(s.title.as_deref(), Some("Call: Anna"), "an unquoted colon is still the title");
        assert_eq!(s.description.as_deref(), Some("A call with Anna about the demo."));
        assert_eq!(s.tags, ["meeting", "demo"]);
        assert!(parse_suggestion("I cannot help with that.").is_err());
        let long = "x".repeat(SUGGEST_CHARS + 10);
        assert!(suggest_message("a.md", &long).contains("its beginning"));
        assert!(suggest_prompt(&["Playbook".into()]).contains("Playbook"));
    }
}