//! Import as OKF: documents read on this machine ([`super::extract`]) go to the chat model, which proposes concepts as
//! JSON; Jott writes everything that needs no judgement itself (frontmatter, `sources`, `generated`, footnote
//! definitions, paths) and checks what the model wrote against the documents it read. Nothing is written until the
//! person accepts the proposal, and then only new files: an import never overwrites a concept.
//!
//! The rules follow the `okf-convert` skill: write only what a source supports, cite every claim with a footnote whose
//! label is a `sources[].id`, never record a review, and keep local paths out of the bundle by copying a local
//! original in as an asset under `references/originals/`.

use super::extract::Extracted;
use crate::chat::okf::{check, front_matter, yaml_escape, Check};
use crate::llm::{Message, Reply};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The most characters of one document the model reads in one request. Longer documents are split at headings and
/// blank lines into several requests.
pub const PART_CHARS: usize = 24_000;
/// The most requests one import makes; what is beyond them is left out and the window says so.
pub const MAX_PARTS: usize = 12;
/// Where local originals are copied, from the bundle's top.
pub const ORIGINALS: &str = "references/originals";

/// What the window asks to import into which bundle. `existing` and `types` are filled in by the shell from the
/// bundle on disk, so the model can reuse its vocabulary and avoid its paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub bundle: String,
    pub sources: Vec<Extracted>,
    #[serde(default)]
    pub existing: Vec<String>,
    #[serde(default)]
    pub types: Vec<String>,
}

/// One request's worth of one document.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub source: usize,
    pub index: usize,
    pub of: usize,
    pub text: String,
}

/// A concept the model proposed, as Jott would write it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Concept {
    /// Path inside the bundle, with `.md`.
    pub path: String,
    pub title: String,
    pub source_ids: Vec<String>,
    /// The whole document: frontmatter and body.
    pub text: String,
    #[serde(default)]
    pub check: Check,
    /// Claims whose numbers or code are not in the document they cite.
    #[serde(default)]
    pub grounding: Vec<String>,
    /// A concept with this path is already in the bundle, so this one cannot be written under it.
    #[serde(default)]
    pub exists: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub model: String,
    pub concepts: Vec<Concept>,
    /// What went wrong with a part: an answer that was not the JSON asked for, or one cut short.
    pub problems: Vec<String>,
    /// What the reading or splitting left out.
    pub warnings: Vec<String>,
}

/// The documents split into requests, in order, at most [`MAX_PARTS`].
pub fn parts(request: &Request) -> Vec<Part> {
    let mut out = Vec::new();
    for (source, extracted) in request.sources.iter().enumerate() {
        let pieces = split(&extracted.markdown, PART_CHARS);
        let of = pieces.len();
        for (index, text) in pieces.into_iter().enumerate() {
            out.push(Part { source, index, of, text });
        }
    }
    out.truncate(MAX_PARTS);
    out
}

/// Pieces of at most `limit` characters, cut at a heading, else a blank line, else a line end, else anywhere.
fn split(text: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text.trim();
    while rest.chars().count() > limit {
        let hard = rest.char_indices().nth(limit).map_or(rest.len(), |(i, _)| i);
        let window = &rest[..hard];
        let floor = hard / 2;
        let cut = [window.rfind("\n#"), window.rfind("\n\n"), window.rfind('\n')]
            .into_iter()
            .flatten()
            .find(|&i| i > floor)
            .map_or(hard, |i| i + 1);
        out.push(rest[..cut].trim().to_string());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() || out.is_empty() {
        out.push(rest.to_string());
    }
    out
}

pub fn system_prompt() -> String {
    "You turn documents into concepts for an Open Knowledge Format (OKF) knowledge base.\n\
     A concept is one Markdown document about one topic: a policy, a process, a person, a system, a metric, a term, \
     a decision. Split a document into several concepts when it covers several topics; keep one concept when it covers \
     one.\n\
     \n\
     Answer with JSON only, no ``` around it, in exactly this shape:\n\
     {\"concepts\": [{\"path\": \"policies/travel-expenses\", \"type\": \"Policy\", \"title\": \"Travel expenses\", \
     \"description\": \"One sentence: what this is and when to use it.\", \"tags\": [\"travel\", \"finance\"], \
     \"status\": \"draft\", \"body\": \"Markdown text\"}]}\n\
     \n\
     RULES\n\
     - Write only what the document says. Never invent facts, numbers, names, dates, owners or links.\n\
     - End every sentence, list item or table row that states a fact with the footnote [^SOURCE] using the source id \
     you are given, for example: Hotels are booked up to 150 EUR per night.[^SOURCE]. You may add a locator in words \
     in the same sentence, such as (p. 12) or (slide 4). Do not write the footnote definitions.\n\
     - path: lowercase words with hyphens, in a folder named after the kind of thing, without .md. Never index or log. \
     Do not reuse a path from the list of existing concepts.\n\
     - type: a short name. Reuse a type already used in the knowledge base when it fits.\n\
     - status: \"draft\" when the document is incomplete, unclear or a transcript; otherwise leave it out.\n\
     - body: start with one to three sentences saying what this is and what it covers, then use # headings. Use \
     Markdown tables for tables. No frontmatter, no [[wikilinks]]. Link only to existing concepts, written as \
     [text](path.md) relative to the concept.\n\
     - Keep the document's language.\n"
        .to_string()
}

pub fn messages(request: &Request, part: &Part) -> Vec<Message> {
    let source = &request.sources[part.source];
    let mut user = String::new();
    if !request.types.is_empty() {
        user.push_str(&format!("Types already used: {}.\n", request.types.join(", ")));
    }
    if !request.existing.is_empty() {
        let shown: Vec<&str> = request.existing.iter().take(200).map(String::as_str).collect();
        user.push_str(&format!("Existing concepts: {}.\n", shown.join(", ")));
    }
    let title = source.title.as_deref().unwrap_or(&source.file_name);
    let of = if part.of > 1 { format!(", part {} of {}", part.index + 1, part.of) } else { String::new() };
    user.push_str(&format!(
        "Source id: {}\nDocument: {title} ({}{of})\n\n{}\n\nAnswer with the JSON only. Use [^{}] as the footnote.",
        source.source_id, source.kind, part.text, source.source_id
    ));
    vec![Message::system(system_prompt()), Message::user(user)]
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    concepts: Vec<Proposed>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Proposed {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    title: String,
    description: String,
    tags: Vec<String>,
    status: Option<String>,
    body: String,
}

/// The model's answers turned into concepts the person can review.
pub fn proposal(request: &Request, parts: &[Part], replies: &[Reply], model: &str, at: &str) -> Proposal {
    let mut out = Proposal { model: model.to_string(), concepts: Vec::new(), problems: Vec::new(), warnings: Vec::new() };
    for source in &request.sources {
        for warning in &source.warnings {
            out.warnings.push(format!("{}: {warning}", source.file_name));
        }
    }
    let all: usize = request.sources.iter().map(|s| split(&s.markdown, PART_CHARS).len()).sum();
    if all > parts.len() {
        out.warnings.push(format!(
            "Only the first {} of {all} parts were sent to the model; import the rest separately.",
            parts.len()
        ));
    }
    let mut taken: Vec<String> = request.existing.iter().map(|e| e.to_lowercase()).collect();
    for (part, reply) in parts.iter().zip(replies) {
        let source = &request.sources[part.source];
        let label = if part.of > 1 { format!("{} (part {} of {})", source.file_name, part.index + 1, part.of) } else { source.file_name.clone() };
        if reply.finish_reason.as_deref() == Some("length") {
            out.problems.push(format!("{label}: the model ran out of room, so its answer may be missing concepts."));
        }
        let answer = match parse(&reply.text) {
            Ok(answer) => answer,
            Err(why) => {
                out.problems.push(format!("{label}: {why}"));
                continue;
            }
        };
        if answer.concepts.is_empty() {
            out.problems.push(format!("{label}: the model proposed no concepts."));
        }
        for proposed in answer.concepts {
            let base = concept_path(&proposed.path, &proposed.title);
            let mut path = base.clone();
            let mut n = 2;
            let exists = request.existing.iter().any(|e| e.eq_ignore_ascii_case(&base));
            while taken.contains(&path.to_lowercase()) {
                path = format!("{base}-{n}");
                n += 1;
            }
            taken.push(path.to_lowercase());
            let text = render(&proposed, source, model, at);
            out.concepts.push(Concept {
                path: format!("{path}.md"),
                title: if proposed.title.trim().is_empty() { path.rsplit('/').next().unwrap_or(&path).to_string() } else { proposed.title.trim().to_string() },
                source_ids: vec![source.source_id.clone()],
                check: check(&text),
                grounding: grounding(&text, &request.sources),
                exists: exists && path == base,
                text,
            });
        }
    }
    out
}

/// The JSON in a model's answer: models put fences and sentences around it however they are asked.
fn parse(answer: &str) -> Result<Answer, String> {
    let start = answer.find('{');
    let end = answer.rfind('}');
    let (Some(start), Some(end)) = (start, end) else {
        return Err("the model did not answer with JSON. Try again, or use a larger model.".to_string());
    };
    if end < start {
        return Err("the model did not answer with JSON. Try again, or use a larger model.".to_string());
    }
    serde_json::from_str(&answer[start..=end]).map_err(|e| format!("the model's JSON could not be read ({e}). Try again, or use a larger model."))
}

/// A path OKF and every file system accept: lowercase segments of letters, digits and hyphens, never `index` or
/// `log`, without `.md`.
fn concept_path(path: &str, title: &str) -> String {
    let path = path.trim().trim_end_matches(".md").replace('\\', "/");
    let mut segments: Vec<String> = path.split('/').map(segment).filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        segments.push(segment(title));
    }
    if segments.last().is_none_or(|s| s.is_empty()) {
        segments.push("concept".to_string());
    }
    let last = segments.last_mut().expect("one segment at least");
    if last == "index" || last == "log" {
        last.push_str("-concept");
    }
    segments.join("/")
}

fn segment(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(60).collect::<String>().trim_matches('-').to_string()
}

/// The resource a source gets in `sources`: its URL, or the copy of the original in the bundle.
pub fn resource(source: &Extracted) -> String {
    if source.origin.starts_with("http://") || source.origin.starts_with("https://") {
        source.origin.clone()
    } else {
        format!("/{ORIGINALS}/{}", original_name(source))
    }
}

/// The original's file name inside the bundle: safe characters only, and a Markdown original gets `.txt` added so it
/// is an asset there, not a page without frontmatter.
pub fn original_name(source: &Extracted) -> String {
    let name = source.file_name.rsplit(['/', '\\']).next().unwrap_or(&source.file_name);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    let stem = match segment(stem) {
        s if s.is_empty() => source.source_id.clone(),
        s => s,
    };
    let ext = ext.to_ascii_lowercase();
    match ext.as_str() {
        "" => stem,
        "md" | "markdown" => format!("{stem}.{ext}.txt"),
        _ => format!("{stem}.{ext}"),
    }
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", yaml_escape(&text.split_whitespace().collect::<Vec<_>>().join(" ")))
}

fn render(proposed: &Proposed, source: &Extracted, model: &str, at: &str) -> String {
    let kind = if proposed.kind.trim().is_empty() { "Reference" } else { proposed.kind.trim() };
    let mut front = vec![format!("type: {}", quoted(kind))];
    if !proposed.title.trim().is_empty() {
        front.push(format!("title: {}", quoted(&proposed.title)));
    }
    if !proposed.description.trim().is_empty() {
        front.push(format!("description: {}", quoted(&proposed.description)));
    }
    let tags: Vec<String> = proposed
        .tags
        .iter()
        .map(|t| t.trim().trim_start_matches('#').to_lowercase())
        .filter(|t| !t.is_empty())
        .map(|t| quoted(&t))
        .collect();
    if !tags.is_empty() {
        front.push(format!("tags: [{}]", tags.join(", ")));
    }
    if let Some(status) = proposed.status.as_deref().map(str::trim).filter(|s| ["draft", "stable", "deprecated"].contains(s)) {
        front.push(format!("status: {status}"));
    }
    front.push("sources:".to_string());
    front.push(format!("  - id: {}", quoted(&source.source_id)));
    front.push(format!("    title: {}", quoted(source.title.as_deref().unwrap_or(&source.file_name))));
    front.push(format!("    resource: {}", quoted(&resource(source))));
    if let Some(modified) = source.modified.as_deref().filter(|m| !m.trim().is_empty()) {
        front.push(format!("    last_modified: {}", quoted(modified)));
    }
    front.push(format!("generated: {{ by: \"jott/{}\", at: \"{at}\" }}", yaml_escape(model)));

    let mut body = proposed.body.replace("\r\n", "\n");
    // A model that wrote frontmatter into the body anyway: Jott's own goes on top.
    if let Some((_, rest)) = front_matter(&body) {
        body = rest;
    }
    let body = body.trim().to_string();
    let label = format!("[^{}]", source.source_id);
    let definition = format!("[^{}]:", source.source_id);
    let mut text = format!("---\n{}\n---\n\n{body}\n", front.join("\n"));
    if body.contains(&label) && !body.contains(&definition) {
        text.push_str(&format!("\n{definition} {}\n", source.title.as_deref().unwrap_or(&source.file_name)));
    }
    text
}

/// Lines that cite a source but state a number or a piece of code that is not in it: the signs of a claim the model
/// made up or changed. Like the `okf-convert` skill's grounding check, this cannot judge words, only tokens.
pub fn grounding(text: &str, sources: &[Extracted]) -> Vec<String> {
    let Some((_, body)) = front_matter(&text.replace("\r\n", "\n")) else { return Vec::new() };
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.starts_with("[^") {
            continue;
        }
        let cited: Vec<&Extracted> = sources.iter().filter(|s| line.contains(&format!("[^{}]", s.source_id))).collect();
        if cited.is_empty() {
            continue;
        }
        let claim = strip_footnotes(line);
        for token in tokens(&claim) {
            let wanted = without_separators(&token);
            let found = cited.iter().any(|s| s.markdown.contains(&token) || without_separators(&s.markdown).contains(&wanted));
            if !found {
                let ids: Vec<&str> = cited.iter().map(|s| s.source_id.as_str()).collect();
                let excerpt: String = claim.trim().chars().take(90).collect();
                out.push(format!("“{excerpt}” cites {} but {token} is not in it.", ids.join(", ")));
            }
        }
    }
    out
}

/// The text with thousands and decimal separators between digits removed, so 1,250 and 1.250 and 1 250 compare equal.
fn without_separators(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let between = i > 0 && chars[i - 1].is_ascii_digit() && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        if between && matches!(c, '.' | ',' | '\'' | ' ' | '\u{a0}' | '\u{202f}') {
            continue;
        }
        out.push(c);
    }
    out
}

fn strip_footnotes(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find("[^") {
        out.push_str(&rest[..start]);
        match rest[start..].find(']') {
            Some(end) => rest = &rest[start + end + 1..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Numbers (with their separators) and inline code in a claim. Locators such as "p. 12" or "slide 4" are not claims.
fn tokens(claim: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (i, piece) in claim.split('`').enumerate() {
        if i % 2 == 1 {
            if !piece.trim().is_empty() {
                out.push(piece.to_string());
            }
            continue;
        }
        let chars: Vec<char> = piece.chars().collect();
        let mut j = 0;
        while j < chars.len() {
            if chars[j].is_ascii_digit() {
                let start = j;
                while j < chars.len() && (chars[j].is_ascii_digit() || (matches!(chars[j], '.' | ',' | ':' | '/' | '-') && chars.get(j + 1).is_some_and(char::is_ascii_digit))) {
                    j += 1;
                }
                let token: String = chars[start..j].iter().collect();
                let before: String = chars[..start].iter().collect::<String>().to_lowercase();
                let before = before.trim_end();
                let locator = ["p.", "pp.", "page", "slide", "seite", "folie", "sheet", "part", "row", "zeile"].iter().any(|w| before.ends_with(w));
                if !locator {
                    out.push(token);
                }
            } else {
                j += 1;
            }
        }
    }
    out
}

/// One document read for import, or why it could not be.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    pub input: String,
    pub source: Option<Extracted>,
    pub error: Option<String>,
}

/// Reads documents for import on this machine: files from disk, URLs fetched directly. No conversion service sees
/// them.
pub async fn read(paths: Vec<String>, urls: Vec<String>) -> Vec<Read> {
    let mut out = Vec::new();
    for path in paths {
        let job = tokio::task::spawn_blocking({
            let path = path.clone();
            move || super::extract::extract_file(Path::new(&path))
        });
        out.push(match job.await {
            Ok(Ok(source)) => Read { input: path, source: Some(source), error: None },
            Ok(Err(error)) => Read { input: path, source: None, error: Some(error.to_string()) },
            Err(e) => Read { input: path, source: None, error: Some(e.to_string()) },
        });
    }
    if urls.is_empty() {
        return out;
    }
    let client = match reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).build() {
        Ok(client) => client,
        Err(e) => {
            out.extend(urls.into_iter().map(|input| Read { input, source: None, error: Some(e.to_string()) }));
            return out;
        }
    };
    for url in urls {
        out.push(match super::extract::fetch_url(&client, &url).await {
            Ok(source) => Read { input: url, source: Some(source), error: None },
            Err(error) => Read { input: url, source: None, error: Some(error.to_string()) },
        });
    }
    out
}

/// What the person accepted: the concepts as they edited them, and the sources they came from.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Accepted {
    pub bundle: String,
    pub concepts: Vec<AcceptedConcept>,
    pub sources: Vec<Extracted>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedConcept {
    pub path: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Written {
    /// Concepts written, vault-relative.
    pub concepts: Vec<String>,
    /// Originals copied into the bundle, vault-relative.
    pub originals: Vec<String>,
    /// Index files Jott regenerated.
    pub indexes: Vec<String>,
}

/// Write the accepted concepts, the originals they cite, a log entry and the bundle's indexes. Everything is checked
/// before the first byte is written, so a refused import leaves the bundle as it was.
pub fn write(root: &Path, accepted: &Accepted, today: &str) -> Result<Written, String> {
    let bundle = accepted.bundle.trim_matches('/');
    if bundle.is_empty() {
        return Err("Choose an OKF bundle to import into.".to_string());
    }
    if super::bundle::find_bundles(root).iter().all(|b| b.rel != bundle) {
        return Err(format!("{bundle} is not an OKF bundle: it has no index.md with okf_version."));
    }
    if accepted.concepts.is_empty() {
        return Err("Nothing is selected to import.".to_string());
    }
    let mut plan: Vec<(String, &AcceptedConcept)> = Vec::new();
    for concept in &accepted.concepts {
        let path = concept.path.trim().trim_start_matches('/').replace('\\', "/");
        let name = path.rsplit('/').next().unwrap_or(&path).to_lowercase();
        if !path.ends_with(".md") || path.split('/').any(|s| s.is_empty() || s == "." || s == ".." || s.starts_with('.')) {
            return Err(format!("{path} is not a path for a concept: use folders and a name ending in .md."));
        }
        if name == "index.md" || name == "log.md" {
            return Err(format!("{path}: index.md and log.md are reserved in OKF."));
        }
        let rel = format!("{bundle}/{path}");
        if plan.iter().any(|(r, _)| r.eq_ignore_ascii_case(&rel)) {
            return Err(format!("{path} is in the import twice."));
        }
        if root.join(&rel).exists() {
            return Err(format!("{rel} already exists, and an import never overwrites a concept. Give it another path."));
        }
        let problems = check(&concept.text);
        if let Some(first) = problems.errors.first() {
            return Err(format!("{path}: {first}"));
        }
        plan.push((rel, concept));
    }

    let mut originals = Vec::new();
    for source in &accepted.sources {
        let resource = resource(source);
        if resource.starts_with("http") || !plan.iter().any(|(_, c)| c.text.contains(&resource)) {
            continue;
        }
        let bytes = std::fs::read(&source.origin).map_err(|e| format!("{} could not be read again to copy it into the bundle ({e}).", source.file_name))?;
        let rel = format!("{bundle}{resource}");
        match std::fs::read(root.join(&rel)) {
            Ok(existing) if existing == bytes => continue,
            Ok(_) => return Err(format!("{rel} already exists with other content. Rename one of them and import again.")),
            Err(_) => {}
        }
        originals.push((rel, bytes));
    }

    let mut written = Written { concepts: Vec::new(), originals: Vec::new(), indexes: Vec::new() };
    for (rel, bytes) in originals {
        crate::vault::files::write_note(root, &rel, &bytes).map_err(|e| e.to_string())?;
        written.originals.push(rel);
    }
    let mut log = Vec::new();
    for (rel, concept) in &plan {
        crate::vault::files::write_note(root, rel, concept.text.as_bytes()).map_err(|e| e.to_string())?;
        let path = &rel[bundle.len() + 1..];
        let fields = crate::chat::okf_fields::fields(&concept.text, 0);
        let title = fields.title.unwrap_or_else(|| path.trim_end_matches(".md").to_string());
        let from: Vec<String> = accepted
            .sources
            .iter()
            .filter(|s| concept.text.contains(&format!("id: \"{}\"", yaml_escape(&s.source_id))))
            .map(|s| s.title.clone().unwrap_or_else(|| s.file_name.clone()))
            .collect();
        let from = if from.is_empty() { String::new() } else { format!(" from {}", from.join(", ")) };
        log.push(format!("* **Creation**: [{title}]({}){from}, imported with Jott.", path.replace(' ', "%20")));
        written.concepts.push(rel.clone());
    }
    super::bundle::append_log(root, bundle, today, &log)?;
    written.indexes = super::bundle::refresh_indexes(root, bundle)?;
    Ok(written)
}

/// The concepts already in a bundle (paths inside it, without `.md`) and the types they use, for the model's prompt.
pub fn existing(root: &Path, bundle: &str) -> (Vec<String>, Vec<String>) {
    let top = root.join(bundle);
    let mut ids = Vec::new();
    let mut types: Vec<String> = Vec::new();
    for entry in walkdir::WalkDir::new(&top).into_iter().filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.')).flatten() {
        let path = entry.path();
        if !entry.file_type().is_file() || path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name == "index.md" || name == "log.md" {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        let fields = crate::chat::okf_fields::fields(&text, 0);
        let Some(kind) = fields.kind else { continue };
        let Ok(rel) = path.strip_prefix(&top) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        ids.push(rel.trim_end_matches(".md").to_string());
        if !types.contains(&kind) {
            types.push(kind);
        }
    }
    ids.sort();
    types.sort();
    (ids, types)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(markdown: &str) -> Extracted {
        Extracted {
            source_id: "travel-policy".into(),
            kind: "docx".into(),
            origin: "C:\\docs\\Travel Policy.docx".into(),
            file_name: "Travel Policy.docx".into(),
            title: Some("Travel Policy 2026".into()),
            author: None,
            modified: Some("2026-03-01T10:00:00Z".into()),
            markdown: markdown.into(),
            sha256: "00".into(),
            warnings: vec![],
        }
    }

    fn reply(text: &str) -> Reply {
        Reply { text: text.into(), tool_calls: vec![], finish_reason: Some("stop".into()) }
    }

    #[test]
    fn a_long_document_is_split_at_headings_within_the_limit() {
        let text = format!("# One\n{}\n# Two\n{}\n", "a ".repeat(30), "b ".repeat(30));
        let pieces = split(&text, 70);
        assert_eq!(pieces.len(), 2, "{pieces:?}");
        assert!(pieces[0].starts_with("# One") && pieces[1].starts_with("# Two"), "{pieces:?}");
        assert_eq!(split("short", 70), ["short"]);
    }

    #[test]
    fn a_proposal_becomes_concepts_with_sources_generated_and_footnotes() {
        let request = Request { bundle: "kb".into(), sources: vec![source("Hotels up to 150 EUR per night.")], existing: vec!["policies/travel".into()], types: vec![] };
        let parts = parts(&request);
        let answer = "Here you go:\n```json\n{\"concepts\":[{\"path\":\"Policies/Travel\",\"type\":\"Policy\",\"title\":\"Travel: hotels\",\
                      \"description\":\"Hotel limits.\",\"tags\":[\"#Travel\"],\"status\":\"draft\",\
                      \"body\":\"Hotels cost up to 150 EUR per night.[^travel-policy] Taxis up to 80 EUR.[^travel-policy] See (p. 3).\"}]}\n```";
        let p = proposal(&request, &parts, &[reply(answer)], "qwen3", "2026-12-15T12:00:00Z");
        assert!(p.problems.is_empty(), "{p:?}");
        let c = &p.concepts[0];
        assert_eq!(c.path, "policies/travel-2.md", "an existing path is never proposed again");
        assert!(!c.exists);
        assert_eq!(
            c.text,
            "---\ntype: \"Policy\"\ntitle: \"Travel: hotels\"\ndescription: \"Hotel limits.\"\ntags: [\"travel\"]\nstatus: draft\nsources:\n  - id: \"travel-policy\"\n    title: \"Travel Policy 2026\"\n    resource: \"/references/originals/travel-policy.docx\"\n    last_modified: \"2026-03-01T10:00:00Z\"\ngenerated: { by: \"jott/qwen3\", at: \"2026-12-15T12:00:00Z\" }\n---\n\nHotels cost up to 150 EUR per night.[^travel-policy] Taxis up to 80 EUR.[^travel-policy] See (p. 3).\n\n[^travel-policy]: Travel Policy 2026\n"
        );
        assert_eq!(c.check, Check::default(), "{:?}", c.check);
        assert_eq!(c.grounding.len(), 1, "{:?}", c.grounding);
        assert!(c.grounding[0].contains("80"), "{:?}", c.grounding);
    }

    #[test]
    fn an_answer_that_is_not_json_is_a_problem_not_a_failure() {
        let request = Request { bundle: "kb".into(), sources: vec![source("x")], existing: vec![], types: vec![] };
        let p = proposal(&request, &parts(&request), &[reply("Sorry, I can't.")], "m", "2026-01-01T00:00:00Z");
        assert!(p.concepts.is_empty());
        assert!(p.problems[0].contains("did not answer with JSON"), "{p:?}");
    }

    #[test]
    fn paths_are_safe_and_never_reserved() {
        assert_eq!(concept_path("Policies/Index", ""), "policies/index-concept");
        assert_eq!(concept_path("../../etc/Passwd.md", ""), "etc/passwd");
        assert_eq!(concept_path("", "Über Reisen!"), "über-reisen");
        let mut md = source("");
        md.file_name = "My Notes.md".into();
        assert_eq!(original_name(&md), "my-notes.md.txt");
        md.origin = "https://example.com/a".into();
        assert_eq!(resource(&md), "https://example.com/a");
    }

    #[test]
    fn numbers_written_differently_still_count_as_grounded() {
        let sources = [source("Budget: 1.250 EUR, code `SAP-42`.")];
        let text = "---\ntype: X\n---\nThe budget is 1,250 EUR.[^travel-policy] Use `SAP-42`.[^travel-policy] On slide 9.[^travel-policy]\n";
        assert!(grounding(text, &sources).is_empty(), "{:?}", grounding(text, &sources));
    }
}
