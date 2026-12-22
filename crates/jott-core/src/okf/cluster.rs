//! Filing converted notes and batch-clustering loose vault notes into an Open Knowledge Format (OKF v0.3) bundle,
//! archiving the raw originals under `<bundle>/references/originals/*.md.txt` with `sources` provenance, and
//! rewriting incoming links across the vault so nothing breaks.

use crate::chat::local::rfc3339_utc;
use crate::chat::okf::{
    accept, blocks_of, check, convert_wikilinks, folder_for_type, front_matter, sanitize_concept_subpath, slug_segment,
    yaml_escape, Block, Check, RouteContext, Within,
};
use crate::chat::okf_fields::fields;
use crate::llm::{Message, Reply};
use crate::okf::bundle::{append_log, bundle_for, find_bundles, init_bundle, refresh_indexes, Bundle, NewBundle};
use crate::okf::extract::Extracted;
use crate::okf::import::{grounding, ORIGINALS, PART_CHARS};
use crate::vault::files::{self, PathGuard};
use crate::vault::images::resolve_relative_in_vault;
use crate::vault::links::{apply_relink, plan_relink, LinkRewriteDto};
use crate::vault::stamps::Stamps;
use crate::vault::walk::{walk, EntryKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::time::UNIX_EPOCH;
use yaml_rust2::{Yaml, YamlLoader};

/// Default bundle folder when a vault has no bundle yet (`root` is reserved by `np`'s `INDEX.md`).
pub const DEFAULT_BUNDLE: &str = "knowledge";
const MAX_RELATED_CONCEPTS: usize = 3;
const RELATED_EXCERPT_CHARS: usize = 4_000;
const MAX_CLUSTER_PARTS: usize = 12;

/// Summary of an existing concept in a bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExistingConcept {
    /// Path inside the bundle, ending in `.md`, e.g. `projects/data-platform.md`.
    pub path: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub description: String,
}

/// Which bundle single-note filing or batch clustering should target by default.
pub fn default_bundle_for(root: &Path, current_rel: Option<&str>) -> String {
    if let Some(rel) = current_rel {
        if let Some(bundle) = bundle_for(root, rel).filter(|b| !b.rel.is_empty()) {
            return bundle.rel;
        }
    }
    let bundles: Vec<Bundle> = find_bundles(root).into_iter().filter(|b| !b.rel.is_empty()).collect();
    if let Some(kb) = bundles.iter().find(|b| b.rel == DEFAULT_BUNDLE) {
        return kb.rel.clone();
    }
    bundles.into_iter().next().map(|b| b.rel).unwrap_or_else(|| DEFAULT_BUNDLE.to_string())
}

/// Ensures `bundle_rel` is an OKF bundle on disk, creating it (with `index.md` and `log.md`) when missing.
pub fn ensure_bundle(root: &Path, bundle_rel: &str, today: &str) -> Result<Bundle, String> {
    let clean = bundle_rel.replace('\\', "/").trim().trim_matches('/').to_string();
    if clean.is_empty() {
        return Err("Choose a folder inside the vault for the OKF bundle, for example \"knowledge\".".to_string());
    }
    if let Some(found) = find_bundles(root).into_iter().find(|b| b.rel == clean) {
        return Ok(found);
    }
    let last = clean.rsplit('/').next().unwrap_or(&clean);
    let mut chars = last.replace(['-', '_'], " ").chars().collect::<Vec<_>>();
    if let Some(first) = chars.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    let title: String = chars.into_iter().collect();
    init_bundle(
        root,
        &NewBundle {
            folder: clean,
            title: if title.trim().is_empty() { "Knowledge".to_string() } else { title },
            description: "Knowledge base curated in Jott.".to_string(),
            license: None,
        },
        today,
    )
}

/// Reads every concept currently inside `bundle_rel` (`bundle_subpath.md -> full_text`) and structured metadata.
pub fn scan_bundle_concepts(root: &Path, bundle_rel: &str) -> (Vec<ExistingConcept>, HashMap<String, String>) {
    let clean = bundle_rel.replace('\\', "/").trim().trim_matches('/').to_string();
    if clean.is_empty() {
        return (Vec::new(), HashMap::new());
    }
    let top = root.join(&clean);
    if !top.is_dir() {
        return (Vec::new(), HashMap::new());
    }
    let mut list = Vec::new();
    let mut texts = HashMap::new();
    let walker = walkdir::WalkDir::new(&top)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
    for entry in walker.flatten() {
        let path = entry.path();
        if !entry.file_type().is_file() || path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("md")) {
            continue;
        }
        let Ok(rel_os) = path.strip_prefix(&top) else { continue };
        let sub = rel_os.to_string_lossy().replace('\\', "/");
        if sub.starts_with("references/") {
            continue;
        }
        let name = sub.rsplit('/').next().unwrap_or(&sub).to_ascii_lowercase();
        if name == "index.md" || name == "log.md" {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        let parsed = fields(&text, 0);
        let Some(kind) = parsed.kind else { continue };
        let title = parsed
            .title
            .unwrap_or_else(|| sub.trim_end_matches(".md").rsplit('/').next().unwrap_or(&sub).to_string());
        let description = parsed.description.unwrap_or_default();
        texts.insert(sub.clone(), text);
        list.push(ExistingConcept { path: sub, kind, title, description });
    }
    list.sort_by(|a, b| a.path.cmp(&b.path));
    (list, texts)
}

/// Builds the [`RouteContext`] for converting one note into `bundle_rel`, combining folder/type catalogs with
/// `np` semantic search hits and lexical overlap.
pub fn build_route_context(
    root: &Path,
    bundle_rel: &str,
    note_rel: &str,
    note_text: &str,
    np_hits: &[String],
) -> (RouteContext, HashMap<String, String>) {
    let clean = bundle_rel.replace('\\', "/").trim().trim_matches('/').to_string();
    let (concepts, texts) = scan_bundle_concepts(root, &clean);
    let mut folders = BTreeSet::new();
    let mut types = BTreeSet::new();
    let mut catalog = Vec::new();
    for c in &concepts {
        if let Some((folder, _)) = c.path.rsplit_once('/') {
            if !folder.is_empty() && !folder.starts_with("references") {
                folders.insert(folder.to_string());
            }
        }
        types.insert(c.kind.clone());
        let desc = if c.description.is_empty() { String::new() } else { format!(": {}", c.description) };
        catalog.push(format!("{} — {} ({}){desc}", c.path, c.title, c.kind));
    }

    let note_words = significant_words(&format!("{} {}", note_title(note_rel, note_text), take_chars(note_text, 600)));
    let prefix = format!("{clean}/");
    let mut scored: Vec<(usize, &ExistingConcept)> = concepts
        .iter()
        .filter(|c| !format!("{clean}/{}", c.path).eq_ignore_ascii_case(note_rel))
        .map(|c| {
            let full_rel = format!("{clean}/{}", c.path);
            let mut score = 0usize;
            if let Some(pos) = np_hits.iter().position(|h| h.strip_prefix(&prefix).is_some_and(|s| s == c.path) || h == &full_rel) {
                score += 100usize.saturating_sub(pos * 10);
            }
            let concept_words = significant_words(&format!("{} {} {}", c.path, c.title, c.description));
            score += note_words.intersection(&concept_words).count() * 15;
            (score, c)
        })
        .filter(|(score, _)| *score > 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));

    let related: Vec<(String, String)> = scored
        .into_iter()
        .take(MAX_RELATED_CONCEPTS)
        .filter_map(|(_, c)| {
            let full = texts.get(&c.path)?;
            Some((c.path.clone(), take_chars(full, RELATED_EXCERPT_CHARS)))
        })
        .collect();

    (
        RouteContext {
            bundle: clean,
            folders: folders.into_iter().collect(),
            types: types.into_iter().collect(),
            catalog,
            related,
        },
        texts,
    )
}

fn take_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((idx, _)) => format!("{}\n…", text[..idx].trim_end()),
        None => text.to_string(),
    }
}

fn significant_words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_lowercase())
        .filter(|w| w.chars().count() >= 3)
        .collect()
}

pub fn note_title(rel: &str, text: &str) -> String {
    let parsed = fields(text, 0);
    if let Some(title) = parsed.title.filter(|t| !t.trim().is_empty()) {
        return title;
    }
    let normal = text.replace("\r\n", "\n");
    let body = match front_matter(&normal) {
        Some((_, b)) => b,
        None => normal,
    };
    for line in body.lines() {
        if let Some(h1) = line.trim().strip_prefix("# ") {
            let t = h1.trim();
            if !t.is_empty() {
                return t.to_string();
            }
        }
    }
    let name = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    name.strip_suffix(".md")
        .or_else(|| name.strip_suffix(".MD"))
        .unwrap_or(name)
        .to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArchiveSlot {
    Fresh,
    IdenticalExisting,
}

/// Computes `<bundle>/references/originals/<slug>[-N].md.txt` so the archived Markdown note is an asset (neither
/// double-indexed by `np` nor flagged as frontmatter-less Markdown by `check_bundle`).
fn archive_slot_for(root: &Path, bundle_rel: &str, source_rel: &str, raw_bytes: &[u8]) -> (String, ArchiveSlot) {
    let normal = source_rel.replace('\\', "/");
    let without_ext = normal
        .trim_matches('/')
        .strip_suffix(".md")
        .or_else(|| normal.trim_matches('/').strip_suffix(".MD"))
        .unwrap_or_else(|| normal.trim_matches('/'));
    let slug = slug_segment(&without_ext.replace('/', "-"));
    let stem = if slug.is_empty() { "note".to_string() } else { slug };
    for n in 1usize.. {
        let file = if n == 1 { format!("{stem}.md.txt") } else { format!("{stem}-{n}.md.txt") };
        let rel = format!("{bundle_rel}/{ORIGINALS}/{file}");
        match std::fs::read(root.join(&rel)) {
            Ok(existing) if existing == raw_bytes => return (rel, ArchiveSlot::IdenticalExisting),
            Ok(_) => continue,
            Err(_) => return (rel, ArchiveSlot::Fresh),
        }
    }
    unreachable!()
}

/// Inserts or appends an entry in the concept's `sources` frontmatter block (§5.1), keeping CRLF if present and
/// avoiding duplicates when the same `resource` is already listed.
pub fn attach_archived_source(
    text: &str,
    source_id: &str,
    source_title: &str,
    resource: &str,
    last_modified: Option<&str>,
) -> String {
    let crlf = text.contains("\r\n");
    let normal = text.replace("\r\n", "\n");
    let Some((front, body)) = front_matter(&normal) else {
        return text.to_string();
    };
    // Check whether `sources` already exists and whether `resource` or `id` collides.
    let existing_yaml = YamlLoader::load_from_str(&front.join("\n")).ok().and_then(|d| d.into_iter().next());
    let mut used_ids = HashSet::new();
    let mut already_has_resource = false;
    if let Some(Yaml::Hash(map)) = &existing_yaml {
        if let Some(sources) = map.get(&Yaml::String("sources".into())) {
            let items: Vec<&Yaml> = match sources {
                Yaml::Array(arr) => arr.iter().collect(),
                other => vec![other],
            };
            for item in items {
                if let Yaml::Hash(m) = item {
                    if let Some(Yaml::String(r)) = m.get(&Yaml::String("resource".into())) {
                        if r == resource {
                            already_has_resource = true;
                        }
                    }
                    if let Some(Yaml::String(id)) = m.get(&Yaml::String("id".into())) {
                        used_ids.insert(id.clone());
                    }
                }
            }
        }
    }
    if already_has_resource {
        return text.to_string();
    }

    let mut unique_id = if source_id.is_empty() { "source".to_string() } else { source_id.to_string() };
    if used_ids.contains(&unique_id) {
        for n in 2usize.. {
            let candidate = format!("{unique_id}-{n}");
            if !used_ids.contains(&candidate) {
                unique_id = candidate;
                break;
            }
        }
    }

    let mut item_lines = vec![
        format!("  - id: \"{}\"", yaml_escape(&unique_id)),
        format!("    title: \"{}\"", yaml_escape(&source_title.split_whitespace().collect::<Vec<_>>().join(" "))),
        format!("    resource: \"{}\"", yaml_escape(resource)),
    ];
    if let Some(modified) = last_modified.filter(|m| !m.trim().is_empty()) {
        item_lines.push(format!("    last_modified: \"{}\"", yaml_escape(modified)));
    }

    let mut blocks = blocks_of(&front);
    match blocks.iter().position(|b| b.key == "sources") {
        Some(idx) => {
            let first = blocks[idx].lines.first().cloned().unwrap_or_else(|| "sources:".to_string());
            let inline = first.split_once(':').map(|(_, v)| v.trim()).unwrap_or("");
            if inline.is_empty() || inline.starts_with('#') {
                blocks[idx].lines.extend(item_lines);
            } else {
                // Convert flow `sources: [...]` or `sources: {...}` into clean block list.
                let mut rebuilt = vec!["sources:".to_string()];
                if let Some(Yaml::Hash(map)) = &existing_yaml {
                    if let Some(sources) = map.get(&Yaml::String("sources".into())) {
                        let items: Vec<&Yaml> = match sources {
                            Yaml::Array(arr) => arr.iter().collect(),
                            other => vec![other],
                        };
                        for item in items {
                            if let Yaml::Hash(m) = item {
                                let str_val = |k: &str| match m.get(&Yaml::String(k.into())) {
                                    Some(Yaml::String(s)) => Some(s.as_str()),
                                    _ => None,
                                };
                                if let Some(res) = str_val("resource") {
                                    if let Some(id) = str_val("id") {
                                        rebuilt.push(format!("  - id: \"{}\"", yaml_escape(id)));
                                        if let Some(t) = str_val("title") {
                                            rebuilt.push(format!("    title: \"{}\"", yaml_escape(t)));
                                        }
                                        rebuilt.push(format!("    resource: \"{}\"", yaml_escape(res)));
                                    } else {
                                        rebuilt.push(format!("  - resource: \"{}\"", yaml_escape(res)));
                                    }
                                    if let Some(lm) = str_val("last_modified") {
                                        rebuilt.push(format!("    last_modified: \"{}\"", yaml_escape(lm)));
                                    }
                                }
                            }
                        }
                    }
                }
                rebuilt.extend(item_lines);
                blocks[idx] = Block { key: "sources".to_string(), lines: rebuilt };
            }
        }
        None => {
            let pos = blocks
                .iter()
                .position(|b| b.key == "generated" || b.key == "verified")
                .unwrap_or(blocks.len());
            let mut lines = vec!["sources:".to_string()];
            lines.extend(item_lines);
            blocks.insert(pos, Block { key: "sources".to_string(), lines });
        }
    }

    let mut out = String::from("---\n");
    for line in blocks.iter().flat_map(|b| &b.lines) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(&body);
    if crlf { out.replace('\n', "\r\n") } else { out }
}

/// Retargets relative Markdown links and images (`[label](dest)`, `![alt](dest)`) when a converted note moves from
/// `source_rel` (or `draft_rel`) to `target_rel`, and converts any remaining unambiguous `[[wikilinks]]`.
pub fn retarget_links_for_destination(
    root: &Path,
    text: &str,
    source_rel: &str,
    draft_rel: Option<&str>,
    target_rel: &str,
    vault_files: &[String],
) -> String {
    let converted = convert_wikilinks(text, Within { rel: target_rel, files: vault_files }).text;
    let crlf = converted.contains("\r\n");
    let normal = converted.replace("\r\n", "\n");
    let Some((front, body)) = front_matter(&normal) else {
        return converted;
    };

    let mut bases = Vec::new();
    if let Some(d) = draft_rel.filter(|d| !d.is_empty() && !d.eq_ignore_ascii_case(target_rel)) {
        bases.push(d);
    }
    if !source_rel.is_empty() && !source_rel.eq_ignore_ascii_case(target_rel) && !bases.contains(&source_rel) {
        bases.push(source_rel);
    }
    if bases.is_empty() {
        return converted;
    }

    let mut in_fence = false;
    let mut new_body = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            new_body.push_str(line);
            continue;
        }
        if in_fence || !line.contains("](") {
            new_body.push_str(line);
            continue;
        }
        let has_nl = line.ends_with('\n');
        let bare = line.trim_end_matches('\n');
        let rewritten = rewrite_md_links_in_line(root, bare, &bases, target_rel);
        new_body.push_str(&rewritten);
        if has_nl {
            new_body.push('\n');
        }
    }

    let mut out = String::from("---\n");
    for l in &front {
        out.push_str(l);
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(&new_body);
    if crlf { out.replace('\n', "\r\n") } else { out }
}

fn rewrite_md_links_in_line(root: &Path, line: &str, bases: &[&str], target_rel: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    let mut in_code = false;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            out.push('`');
            i += 1;
            continue;
        }
        if in_code {
            let ch = line[i..].chars().next().expect("valid utf8");
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let is_img = bytes[i] == b'!' && i + 1 < bytes.len() && bytes[i + 1] == b'[';
        if is_img || bytes[i] == b'[' {
            let bracket_open = if is_img { i + 1 } else { i };
            if bracket_open + 1 < bytes.len() && bytes[bracket_open + 1] != b'[' {
                if let Some(close_rel) = find_closing(&line[bracket_open + 1..], b'[', b']') {
                    let bracket_close = bracket_open + 1 + close_rel;
                    if bracket_close + 1 < bytes.len() && bytes[bracket_close + 1] == b'(' {
                        let paren_open = bracket_close + 1;
                        if let Some(paren_rel) = find_closing(&line[paren_open + 1..], b'(', b')') {
                            let end = paren_open + 1 + paren_rel + 1;
                            let prefix = &line[i..=bracket_close];
                            let inside = line[paren_open + 1..paren_open + 1 + paren_rel].trim();
                            if let Some(retargeted) = retarget_dest(root, inside, bases, target_rel) {
                                out.push_str(prefix);
                                out.push('(');
                                out.push_str(&retargeted);
                                out.push(')');
                                i = end;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let ch = line[i..].chars().next().expect("valid utf8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_closing(s: &str, open: u8, close: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == open {
            depth += 1;
        } else if bytes[i] == close {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        }
        i += 1;
    }
    None
}

fn retarget_dest(root: &Path, inside: &str, bases: &[&str], target_rel: &str) -> Option<String> {
    if inside.is_empty() || inside.starts_with('#') || inside.starts_with('^') || inside.starts_with('/') || inside.contains("://") || inside.starts_with("mailto:") {
        return None;
    }
    let (raw_dest, angled, title_suffix) = if let Some(rest) = inside.strip_prefix('<') {
        let gt = rest.find('>')?;
        (&rest[..gt], true, &rest[gt + 1..])
    } else {
        match inside.find(char::is_whitespace) {
            Some(ws) => (&inside[..ws], false, &inside[ws..]),
            None => (inside, false, ""),
        }
    };
    let (path_part, frag) = match raw_dest.find(['#', '^']) {
        Some(idx) => (&raw_dest[..idx], &raw_dest[idx..]),
        None => (raw_dest, ""),
    };
    let decoded = percent_decode_simple(path_part);
    if decoded.is_empty() {
        return None;
    }
    // If it already resolves from `target_rel` to an existing file on disk, leave it alone.
    if let Some(already) = resolve_relative_in_vault(target_rel, &decoded) {
        if root.join(&already).exists() {
            return None;
        }
    }
    for base in bases {
        if let Some(resolved_vault_rel) = resolve_relative_in_vault(base, &decoded) {
            if root.join(&resolved_vault_rel).exists() {
                let rel_between = relative_between(target_rel, &resolved_vault_rel);
                let encoded = if angled {
                    format!("<{rel_between}>")
                } else {
                    rel_between.replace(' ', "%20")
                };
                return Some(format!("{encoded}{frag}{title_suffix}"));
            }
        }
    }
    None
}

fn percent_decode_simple(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn relative_between(from_file: &str, to_file: &str) -> String {
    let from_dir: Vec<&str> = from_file
        .rsplit_once('/')
        .map_or("", |(d, _)| d)
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let to_parts: Vec<&str> = to_file.split('/').filter(|s| !s.is_empty()).collect();
    if to_parts.is_empty() {
        return String::new();
    }
    let to_dir = &to_parts[..to_parts.len() - 1];
    let shared = from_dir.iter().zip(to_dir.iter()).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from_dir.len() - shared];
    parts.extend_from_slice(&to_parts[shared..]);
    parts.join("/")
}

/// Request to file one accepted OKF concept into a bundle, optionally merging into an existing concept and archiving
/// the raw note under `<bundle>/references/originals/`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileIntoBundleRequest {
    pub source_rel: String,
    pub original: String,
    pub bundle: String,
    pub concept_path: String,
    #[serde(default)]
    pub draft_rel: Option<String>,
    pub text: String,
    #[serde(default)]
    pub reviewer: Option<String>,
    #[serde(default)]
    pub allow_overwrite: bool,
    #[serde(default = "default_true")]
    pub archive_original: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FiledOutcome {
    pub concept_rel: String,
    pub bundle: String,
    pub archived_to: Option<String>,
    pub merged: bool,
    pub relinked: Vec<String>,
    pub ambiguous_links: Vec<LinkRewriteDto>,
    pub indexes: Vec<String>,
}

/// Files one reviewed OKF concept into `<bundle>/<concept_path>`, archives the original raw note into
/// `<bundle>/references/originals/*.md.txt` (when requested), rewrites unambiguous incoming vault links, appends to
/// `log.md`, and refreshes `index.md` listings.
pub fn file_into_bundle(root: &Path, req: &FileIntoBundleRequest, today: &str, now_ms: i64) -> Result<FiledOutcome, String> {
    let guard = PathGuard::new(root);
    let source_clean = req.source_rel.replace('\\', "/").trim_matches('/').to_string();
    let source_abs = guard.resolve(&source_clean).map_err(|e| e.to_string())?;
    let disk_bytes = files::read_note(root, &source_clean).map_err(|e| e.to_string())?;
    let disk_text = std::str::from_utf8(&disk_bytes).map_err(|e| e.to_string())?;
    if disk_text != req.original {
        return Err(format!(
            "{} changed on disk while you were reviewing, so nothing was replaced or archived. Close and convert again.",
            source_clean
        ));
    }

    let at = rfc3339_utc(now_ms);
    let accepted = accept(&req.text, &req.original, req.reviewer.as_deref(), &at)?;
    let parsed = fields(&accepted, now_ms);

    let sub = validate_concept_subpath(&req.concept_path, parsed.kind.as_deref())?;
    let bundle = ensure_bundle(root, &req.bundle, today)?.rel;
    let target_rel = format!("{bundle}/{sub}");
    guard.resolve(&target_rel).map_err(|e| e.to_string())?;

    let same_file = target_rel.eq_ignore_ascii_case(&source_clean);
    let target_exists = root.join(&target_rel).is_file();
    let merged = target_exists && !same_file;
    if merged && !req.allow_overwrite {
        return Err(format!(
            "{target_rel} already exists in the bundle. Tick \"Merge / overwrite existing concept\" or choose another path."
        ));
    }

    let stamps = Stamps::empty(root);
    let vault_files: Vec<String> = walk(root, &stamps)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind != EntryKind::Folder)
        .map(|e| e.rel)
        .collect();

    let mut final_text = retarget_links_for_destination(
        root,
        &accepted,
        &source_clean,
        req.draft_rel.as_deref(),
        &target_rel,
        &vault_files,
    );

    // Plan incoming link rewrites BEFORE moving or removing `source_clean`.
    let relink_plan = if !same_file && req.archive_original {
        plan_relink(root, &source_clean, &target_rel)
    } else {
        crate::vault::links::RelinkPlanDto { from: source_clean.clone(), to: target_rel.clone(), edits: Vec::new() }
    };

    let mut archived_to = None;
    if req.archive_original {
        let (arch_rel, slot) = archive_slot_for(root, &bundle, &source_clean, &disk_bytes);
        let resource = format!("/{}", &arch_rel[bundle.len() + 1..]);
        let src_title = note_title(&source_clean, &req.original);
        let src_id = slug_segment(source_clean.rsplit('/').next().unwrap_or(&source_clean).trim_end_matches(".md"));
        let modified = std::fs::metadata(&source_abs)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| rfc3339_utc(d.as_millis() as i64));
        final_text = attach_archived_source(&final_text, &src_id, &src_title, &resource, modified.as_deref());

        // Re-check after attaching `sources` so nothing malformed ever lands on disk.
        let recheck = check(&final_text);
        if let Some(err) = recheck.errors.first() {
            return Err(format!("Could not attach provenance source cleanly: {err}"));
        }

        if same_file {
            if slot == ArchiveSlot::Fresh {
                files::write_note(root, &arch_rel, &disk_bytes).map_err(|e| e.to_string())?;
            }
            files::write_note(root, &target_rel, final_text.as_bytes()).map_err(|e| e.to_string())?;
        } else {
            files::write_note(root, &target_rel, final_text.as_bytes()).map_err(|e| e.to_string())?;
            match slot {
                ArchiveSlot::Fresh => {
                    files::move_entry(root, &source_clean, &arch_rel).map_err(|e| e.to_string())?;
                }
                ArchiveSlot::IdenticalExisting => {
                    // Identical original bytes are already in `references/originals/`; remove the duplicate active file.
                    let _ = files::delete_to_trash(root, &source_clean).map_err(|e| e.to_string())?;
                }
            }
        }
        archived_to = Some(arch_rel);
    } else {
        files::write_note(root, &target_rel, final_text.as_bytes()).map_err(|e| e.to_string())?;
    }

    let mut auto_edits = Vec::new();
    let mut ambiguous_links = Vec::new();
    for edit in relink_plan.edits {
        if edit.src.eq_ignore_ascii_case(&target_rel) || edit.src.eq_ignore_ascii_case(&source_clean) {
            continue;
        }
        if edit.ambiguous {
            ambiguous_links.push(edit);
        } else {
            auto_edits.push(edit);
        }
    }
    let relinked = if auto_edits.is_empty() {
        Vec::new()
    } else {
        apply_relink(root, &auto_edits).map_err(|e| e.to_string())?
    };

    let title = fields(&final_text, now_ms)
        .title
        .unwrap_or_else(|| sub.trim_end_matches(".md").to_string());
    let verb = if merged || same_file { "Update" } else { "Creation" };
    let from = if same_file { String::new() } else { format!(" from `{source_clean}`") };
    let log_entry = format!("* **{verb}**: [{title}]({}){from}, filed with Jott.", sub.replace(' ', "%20"));
    append_log(root, &bundle, today, &[log_entry])?;
    let indexes = refresh_indexes(root, &bundle)?;

    Ok(FiledOutcome {
        concept_rel: target_rel,
        bundle,
        archived_to,
        merged,
        relinked,
        ambiguous_links,
        indexes,
    })
}

fn validate_concept_subpath(raw: &str, fallback_kind: Option<&str>) -> Result<String, String> {
    let trimmed = raw.replace('\\', "/").trim().trim_matches('/').to_string();
    if trimmed.is_empty() {
        return Err("Give the concept a path inside the bundle, for example meetings/call-with-anna.md.".to_string());
    }
    let with_md = if trimmed.to_ascii_lowercase().ends_with(".md") {
        trimmed
    } else {
        format!("{trimmed}.md")
    };
    if with_md.split('/').any(|s| s.is_empty() || s == "." || s == ".." || s.starts_with('.')) {
        return Err(format!("\"{with_md}\" is not a valid path inside a bundle."));
    }
    if with_md.starts_with("references/") {
        return Err("Concepts live outside references/; references/originals/ is reserved for archived raw sources.".to_string());
    }
    let name = with_md.rsplit('/').next().unwrap_or(&with_md).to_ascii_lowercase();
    if name == "index.md" || name == "log.md" {
        return Err("index.md and log.md are reserved in OKF; choose another file name.".to_string());
    }
    if !with_md.contains('/') {
        // If the person typed a bare filename without a folder, put it in the type's folder or keep it if intentional?
        // Actually if the user explicitly typed `overview.md`, OKF allows concepts at bundle root too, OR sanitize if
        // empty. Let's allow explicit valid paths as typed while cleaning unsafe characters only when needed.
        let _ = fallback_kind;
    }
    Ok(with_md)
}

// ---- Batch clustering of loose vault notes into an OKF bundle ----

/// A Markdown note in the vault that is outside every OKF bundle and can be clustered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LooseNote {
    pub rel: String,
    pub title: String,
    pub words: usize,
    pub is_concept: bool,
    pub is_today_daily: bool,
}

/// Lists every Markdown note outside OKF bundles (excluding `np`'s `INDEX.md`).
pub fn loose_notes(root: &Path, today: &str) -> Vec<LooseNote> {
    let stamps = Stamps::empty(root);
    let entries = walk(root, &stamps).unwrap_or_default();
    let daily_today = format!("daily/{today}.md");
    let daily_prefix = format!("daily/{today}-");
    let mut out = Vec::new();
    for entry in entries {
        if entry.kind != EntryKind::Note || !entry.rel.to_ascii_lowercase().ends_with(".md") {
            continue;
        }
        if bundle_for(root, &entry.rel).is_some() {
            continue;
        }
        let Ok(bytes) = files::read_note(root, &entry.rel) else { continue };
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };
        let parsed = fields(text, 0);
        let body = match front_matter(&text.replace("\r\n", "\n")) {
            Some((_, b)) => b,
            None => text.to_string(),
        };
        let words = body.split_whitespace().filter(|w| !w.chars().all(|c| "#>*-|`".contains(c))).count();
        let is_today_daily = entry.rel == daily_today || entry.rel.starts_with(&daily_prefix);
        out.push(LooseNote {
            title: note_title(&entry.rel, text),
            rel: entry.rel,
            words,
            is_concept: parsed.concept,
            is_today_daily,
        });
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterRequest {
    pub bundle: String,
    pub rels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusteredConcept {
    /// Path inside the bundle, ending in `.md`.
    pub path: String,
    pub title: String,
    pub source_rels: Vec<String>,
    pub text: String,
    pub check: Check,
    pub grounding: Vec<String>,
    /// True when this concept updates/merges into an existing concept already in the bundle.
    pub merges_existing: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterProposal {
    pub bundle: String,
    pub model: String,
    pub concepts: Vec<ClusteredConcept>,
    pub problems: Vec<String>,
    pub warnings: Vec<String>,
}

/// Prepared batch state before asking the LLM, holding the read vault notes and existing bundle state.
pub struct PreparedCluster {
    pub bundle: String,
    pub notes: Vec<Extracted>,
    /// `source_id -> vault_rel`
    pub rel_by_id: HashMap<String, String>,
    /// `source_id -> planned resource "/references/originals/..."`
    pub resource_by_id: HashMap<String, String>,
    pub folders: Vec<String>,
    pub types: Vec<String>,
    pub catalog: Vec<String>,
    pub existing_texts: HashMap<String, String>,
    pub batches: Vec<Vec<usize>>,
    pub warnings: Vec<String>,
}

pub fn prepare_cluster(root: &Path, request: &ClusterRequest) -> Result<PreparedCluster, String> {
    let bundle = request.bundle.replace('\\', "/").trim().trim_matches('/').to_string();
    if bundle.is_empty() {
        return Err("Choose a folder inside the vault for the OKF bundle, for example \"knowledge\".".to_string());
    }
    if request.rels.is_empty() {
        return Err("Select at least one note to cluster.".to_string());
    }
    let guard = PathGuard::new(root);
    let mut notes = Vec::new();
    let mut rel_by_id = HashMap::new();
    let mut resource_by_id = HashMap::new();
    let mut used_ids = HashSet::new();

    for rel in &request.rels {
        let clean_rel = rel.replace('\\', "/").trim_matches('/').to_string();
        let abs = guard.resolve(&clean_rel).map_err(|e| e.to_string())?;
        let bytes = files::read_note(root, &clean_rel).map_err(|e| e.to_string())?;
        let text = std::str::from_utf8(&bytes).map_err(|e| format!("{clean_rel}: {e}"))?;
        let base_id = {
            let s = slug_segment(&clean_rel.trim_end_matches(".md").replace('/', "-"));
            if s.is_empty() { "note".to_string() } else { s }
        };
        let mut source_id = base_id.clone();
        if used_ids.contains(&source_id) {
            for n in 2usize.. {
                let candidate = format!("{base_id}-{n}");
                if !used_ids.contains(&candidate) {
                    source_id = candidate;
                    break;
                }
            }
        }
        used_ids.insert(source_id.clone());

        let (arch_rel, _) = archive_slot_for(root, &bundle, &clean_rel, &bytes);
        let resource = format!("/{}", &arch_rel[bundle.len() + 1..]);
        let modified = std::fs::metadata(&abs)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| rfc3339_utc(d.as_millis() as i64));
        let title = note_title(&clean_rel, text);
        let file_name = clean_rel.rsplit('/').next().unwrap_or(&clean_rel).to_string();

        rel_by_id.insert(source_id.clone(), clean_rel.clone());
        resource_by_id.insert(source_id.clone(), resource);
        notes.push(Extracted {
            source_id,
            kind: "markdown".to_string(),
            origin: clean_rel,
            file_name,
            title: Some(title),
            author: None,
            modified,
            markdown: text.to_string(),
            sha256: String::new(),
            warnings: Vec::new(),
        });
    }

    let (concepts, existing_texts) = scan_bundle_concepts(root, &bundle);
    let mut folders = BTreeSet::new();
    let mut types = BTreeSet::new();
    let mut catalog = Vec::new();
    for c in &concepts {
        if let Some((f, _)) = c.path.rsplit_once('/') {
            if !f.is_empty() && !f.starts_with("references") {
                folders.insert(f.to_string());
            }
        }
        types.insert(c.kind.clone());
        let desc = if c.description.is_empty() { String::new() } else { format!(": {}", c.description) };
        catalog.push(format!("{} — {} ({}){desc}", c.path, c.title, c.kind));
    }

    // Group notes into batches of up to `PART_CHARS` characters so the model sees multiple notes together and can
    // cluster them into consistent folders and shared concepts.
    let mut batches: Vec<Vec<usize>> = Vec::new();
    let mut current_batch: Vec<usize> = Vec::new();
    let mut current_chars = 0usize;
    let mut warnings = Vec::new();

    for (idx, note) in notes.iter().enumerate() {
        let len = note.markdown.chars().count().min(PART_CHARS);
        if !current_batch.is_empty() && current_chars + len > PART_CHARS {
            batches.push(std::mem::take(&mut current_batch));
            current_chars = 0;
            if batches.len() >= MAX_CLUSTER_PARTS {
                warnings.push(format!(
                    "Only the first {idx} of {} notes fit within the batch limit ({MAX_CLUSTER_PARTS} model requests); cluster the rest next.",
                    notes.len()
                ));
                break;
            }
        }
        current_batch.push(idx);
        current_chars += len;
    }
    if !current_batch.is_empty() && batches.len() < MAX_CLUSTER_PARTS {
        batches.push(current_batch);
    }

    Ok(PreparedCluster {
        bundle,
        notes,
        rel_by_id,
        resource_by_id,
        folders: folders.into_iter().collect(),
        types: types.into_iter().collect(),
        catalog,
        existing_texts,
        batches,
        warnings,
    })
}

pub fn cluster_system_prompt() -> String {
    "You cluster and convert raw Markdown notes into atomic Open Knowledge Format (OKF) concepts inside a knowledge bundle.\n\
     \n\
     CLUSTERING & MERGING\n\
     - Group related notes under consistent topic subfolders (for example `projects/`, `meetings/`, `decisions/`, \
     `people/`, `guides/`, `ideas/`, `reference/`). Reuse existing folders and types from the bundle whenever one fits.\n\
     - Merge two or more notes into ONE concept when they are about the same topic, citing every fact with the \
     footnote `[^source_id]` of the note it came from.\n\
     - Split a note into several concepts when it covers distinct topics.\n\
     - If a note updates an existing concept listed in the bundle, use that existing concept's exact `path` (without `.md`) \
     and include all facts from the note.\n\
     \n\
     Answer with JSON only, no ``` around it, in this exact shape:\n\
     {\"concepts\": [{\"path\": \"projects/data-platform\", \"type\": \"Project\", \"title\": \"Data Platform\", \
     \"description\": \"One sentence saying what this concept is about.\", \"tags\": [\"data\", \"platform\"], \
     \"status\": \"draft\", \"source_ids\": [\"call-with-anna\"], \"body\": \"Markdown text with [^call-with-anna] citations.\"}]}\n\
     \n\
     RULES\n\
     - Write only what the given notes say. Never invent facts, numbers, dates, names or links.\n\
     - End every sentence, list item or table row that states a fact with `[^source_id]` using one of the given note source ids. \
     Do not write the `[^source_id]: ...` footnote definitions at the bottom; Jott writes them.\n\
     - Keep checkboxes `- [ ]` / `- [x]` and task anchors like `^t-7f3a` verbatim.\n\
     - `path`: lowercase words with hyphens inside a topic folder, without `.md`. Never `index`, `log`, or `references/...`.\n\
     - `body`: Markdown with `#` headings. No YAML frontmatter, no `[[wikilinks]]` (write standard relative `[text](other-folder/slug.md)` links between concepts in the bundle).\n\
     - Keep the notes' language.\n"
        .to_string()
}

pub fn cluster_messages(prepared: &PreparedCluster, batch: &[usize]) -> Vec<Message> {
    let mut user = format!("Target OKF bundle: `{}/`\n", prepared.bundle);
    if !prepared.folders.is_empty() {
        user.push_str(&format!("Existing folders in bundle (reuse when fitting): {}\n", prepared.folders.join(", ")));
    }
    if !prepared.types.is_empty() {
        user.push_str(&format!("Types already used: {}\n", prepared.types.join(", ")));
    }
    if !prepared.catalog.is_empty() {
        user.push_str("Existing concepts in bundle:\n");
        for item in prepared.catalog.iter().take(120) {
            user.push_str(&format!("- {item}\n"));
        }
    }
    user.push_str("\nNotes to cluster into OKF concepts:\n");
    for &idx in batch {
        let note = &prepared.notes[idx];
        let title = note.title.as_deref().unwrap_or(&note.file_name);
        let snippet = take_chars(&note.markdown, PART_CHARS);
        user.push_str(&format!(
            "\n=== NOTE source_id: \"{}\" | path: `{}` | title: \"{}\" ===\n{}\n=== END NOTE \"{}\" ===\n",
            note.source_id, note.origin, title, snippet, note.source_id
        ));
    }
    user.push_str("\nAnswer with the JSON object `{\"concepts\": [...]}` only.");
    vec![Message::system(cluster_system_prompt()), Message::user(user)]
}

#[derive(Deserialize)]
struct RawClusterAnswer {
    #[serde(default)]
    concepts: Vec<RawClusterConcept>,
}

#[derive(Deserialize)]
struct RawClusterConcept {
    #[serde(default)]
    path: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    source_ids: Vec<String>,
    #[serde(default)]
    body: String,
}

pub fn finish_cluster_proposal(
    prepared: &PreparedCluster,
    replies: &[Reply],
    model: &str,
    at: &str,
) -> ClusterProposal {
    let mut problems = Vec::new();
    let mut warnings = prepared.warnings.clone();
    let mut by_path: BTreeMap<String, ClusteredConcept> = BTreeMap::new();

    for (batch_idx, reply) in replies.iter().enumerate() {
        if reply.finish_reason.as_deref() == Some("length") {
            warnings.push(format!("Batch {} ran out of model output tokens and may be incomplete.", batch_idx + 1));
        }
        let batch_indices = prepared.batches.get(batch_idx).cloned().unwrap_or_default();
        let Some(parsed) = parse_cluster_json(&reply.text) else {
            problems.push(format!("Batch {} did not return valid JSON concepts.", batch_idx + 1));
            continue;
        };
        for raw in parsed.concepts {
            if raw.body.trim().is_empty() {
                continue;
            }
            let kind = if raw.kind.trim().is_empty() { "Note".to_string() } else { raw.kind.trim().to_string() };
            let sub = sanitize_concept_subpath(
                if raw.path.trim().is_empty() { &raw.title } else { &raw.path },
                Some(&kind),
            )
            .unwrap_or_else(|| format!("{}/note.md", folder_for_type(Some(&kind))));

            // Determine cited source notes: explicit `source_ids`, plus any `[^id]` footnotes in the body, falling back
            // to the batch's note if the batch held a single note.
            let mut cited_ids: Vec<String> = Vec::new();
            for id in &raw.source_ids {
                if prepared.rel_by_id.contains_key(id) && !cited_ids.contains(id) {
                    cited_ids.push(id.clone());
                }
            }
            for &idx in &batch_indices {
                let id = &prepared.notes[idx].source_id;
                if raw.body.contains(&format!("[^{id}]")) && !cited_ids.contains(id) {
                    cited_ids.push(id.clone());
                }
            }
            if cited_ids.is_empty() && batch_indices.len() == 1 {
                cited_ids.push(prepared.notes[batch_indices[0]].source_id.clone());
            }

            let existing_on_disk = prepared
                .existing_texts
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&sub))
                .map(|(k, v)| (k.clone(), v.clone()));
            let canonical_path = existing_on_disk.as_ref().map(|(k, _)| k.clone()).unwrap_or(sub);
            let merges_existing = existing_on_disk.is_some();

            let title = if raw.title.trim().is_empty() {
                canonical_path.trim_end_matches(".md").rsplit('/').next().unwrap_or("Concept").replace('-', " ")
            } else {
                raw.title.trim().to_string()
            };

            let rendered = render_clustered_concept(
                prepared,
                &kind,
                &title,
                &raw.description,
                &raw.tags,
                raw.status.as_deref(),
                &cited_ids,
                &raw.body,
                existing_on_disk.as_ref().map(|(_, t)| t.as_str()),
                by_path.get(&canonical_path).map(|prev| prev.text.as_str()),
                model,
                at,
            );
            let source_rels: Vec<String> = cited_ids
                .iter()
                .filter_map(|id| prepared.rel_by_id.get(id).cloned())
                .collect();

            match by_path.get_mut(&canonical_path) {
                Some(prev) => {
                    for r in source_rels {
                        if !prev.source_rels.contains(&r) {
                            prev.source_rels.push(r);
                        }
                    }
                    prev.check = check(&rendered);
                    prev.grounding = grounding(&rendered, &prepared.notes);
                    prev.text = rendered;
                }
                None => {
                    let chk = check(&rendered);
                    let grd = grounding(&rendered, &prepared.notes);
                    by_path.insert(
                        canonical_path.clone(),
                        ClusteredConcept {
                            path: canonical_path,
                            title,
                            source_rels,
                            text: rendered,
                            check: chk,
                            grounding: grd,
                            merges_existing,
                        },
                    );
                }
            }
        }
    }

    ClusterProposal {
        bundle: prepared.bundle.clone(),
        model: model.to_string(),
        concepts: by_path.into_values().collect(),
        problems,
        warnings,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_clustered_concept(
    prepared: &PreparedCluster,
    kind: &str,
    title: &str,
    description: &str,
    tags: &[String],
    status: Option<&str>,
    cited_ids: &[String],
    raw_body: &str,
    existing_disk_text: Option<&str>,
    previous_batch_text: Option<&str>,
    model: &str,
    at: &str,
) -> String {
    let base_existing = previous_batch_text.or(existing_disk_text);
    let mut body = raw_body.replace("\r\n", "\n");
    if let Some((_, stripped)) = front_matter(&body) {
        body = stripped;
    }
    body = body.trim().to_string();

    if let Some(prev) = base_existing {
        let prev_norm = prev.replace("\r\n", "\n");
        let prev_body = match front_matter(&prev_norm) {
            Some((_, b)) => b.trim().to_string(),
            None => prev_norm.trim().to_string(),
        };
        if !prev_body.is_empty() && !prev_body.contains(&body) && !body.contains(&prev_body) {
            body = format!("{prev_body}\n\n{body}");
        }
    }

    // Ensure footnote definitions exist at the bottom for every `[^id]` used in the body.
    for id in cited_ids {
        let marker = format!("[^{id}]");
        let def = format!("[^{id}]:");
        if body.contains(&marker) && !body.contains(&def) {
            let note_title = prepared
                .notes
                .iter()
                .find(|n| &n.source_id == id)
                .and_then(|n| n.title.as_deref().or(Some(&n.file_name)))
                .unwrap_or(id);
            body.push_str(&format!("\n\n{def} {note_title}"));
        }
    }

    let q = |s: &str| format!("\"{}\"", yaml_escape(&s.split_whitespace().collect::<Vec<_>>().join(" ")));
    let mut front = vec![format!("type: {}", q(kind)), format!("title: {}", q(title))];
    if !description.trim().is_empty() {
        front.push(format!("description: {}", q(description)));
    }
    let mut merged_tags: Vec<String> = Vec::new();
    if let Some(prev) = base_existing {
        for t in fields(prev, 0).tags {
            let clean = t.trim().trim_start_matches('#').to_lowercase();
            if !clean.is_empty() && !merged_tags.contains(&clean) {
                merged_tags.push(clean);
            }
        }
    }
    for t in tags {
        let clean = t.trim().trim_start_matches('#').to_lowercase();
        if !clean.is_empty() && !merged_tags.contains(&clean) {
            merged_tags.push(clean);
        }
    }
    if !merged_tags.is_empty() {
        let quoted_tags: Vec<String> = merged_tags.iter().map(|t| q(t)).collect();
        front.push(format!("tags: [{}]", quoted_tags.join(", ")));
    }
    if let Some(st) = status.map(str::trim).filter(|s| ["draft", "stable", "deprecated"].contains(s)) {
        front.push(format!("status: {st}"));
    }
    front.push(format!("generated: {{ by: \"jott/{}\", at: \"{at}\" }}", yaml_escape(model)));

    // Preserve `verified` history and `sources` from any existing concept being merged into.
    if let Some(prev) = base_existing {
        if let Some((prev_front, _)) = front_matter(&prev.replace("\r\n", "\n")) {
            for block in blocks_of(&prev_front) {
                if matches!(block.key.as_str(), "verified" | "sources") {
                    front.extend(block.lines);
                }
            }
        }
    }

    let mut assembled = format!("---\n{}\n---\n\n{body}\n", front.join("\n"));
    for id in cited_ids {
        if let Some(note) = prepared.notes.iter().find(|n| &n.source_id == id) {
            if let Some(res) = prepared.resource_by_id.get(id) {
                let src_title = note.title.as_deref().unwrap_or(&note.file_name);
                assembled = attach_archived_source(&assembled, id, src_title, res, note.modified.as_deref());
            }
        }
    }
    assembled
}

fn parse_cluster_json(raw: &str) -> Option<RawClusterAnswer> {
    let trimmed = raw.trim();
    if let Ok(ok) = serde_json::from_str::<RawClusterAnswer>(trimmed) {
        return Some(ok);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    (end >= start).then(|| serde_json::from_str::<RawClusterAnswer>(&trimmed[start..=end]).ok()).flatten()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedCluster {
    pub bundle: String,
    pub concepts: Vec<AcceptedClusterConcept>,
    #[serde(default = "default_true")]
    pub archive_originals: bool,
    #[serde(default)]
    pub reviewer: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedClusterConcept {
    pub path: String,
    pub text: String,
    #[serde(default)]
    pub source_rels: Vec<String>,
    #[serde(default)]
    pub allow_overwrite: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClusterWritten {
    pub bundle: String,
    pub concepts: Vec<String>,
    pub archived: Vec<String>,
    pub relinked: Vec<String>,
    pub ambiguous_links: Vec<LinkRewriteDto>,
    pub indexes: Vec<String>,
}

/// Writes accepted batch-clustered concepts into `<bundle>`, moves every cited raw vault note into
/// `<bundle>/references/originals/*.md.txt` (when `archive_originals` is true), rewrites unambiguous incoming links across
/// the vault, updates `log.md`, and regenerates `index.md` files.
pub fn write_cluster(root: &Path, accepted: &AcceptedCluster, today: &str, now_ms: i64) -> Result<ClusterWritten, String> {
    if accepted.concepts.is_empty() {
        return Err("Select at least one concept to write into the bundle.".to_string());
    }
    let guard = PathGuard::new(root);
    let at = rfc3339_utc(now_ms);
    let reviewer = accepted.reviewer.as_deref().map(str::trim).filter(|r| !r.is_empty());

    // 1. Validate every concept path and OKF content before touching disk.
    let bundle_preview = accepted.bundle.replace('\\', "/").trim().trim_matches('/').to_string();
    if bundle_preview.is_empty() {
        return Err("Choose a folder inside the vault for the OKF bundle, for example \"knowledge\".".to_string());
    }

    struct PlannedConcept {
        sub: String,
        target_rel: String,
        text: String,
        source_rels: Vec<String>,
        merged: bool,
    }

    let mut plan: Vec<PlannedConcept> = Vec::new();
    for item in &accepted.concepts {
        let checked_text = accept(&item.text, &item.text, reviewer, &at)?;
        let parsed = fields(&checked_text, now_ms);
        let sub = validate_concept_subpath(&item.path, parsed.kind.as_deref())?;
        let target_rel = format!("{bundle_preview}/{sub}");
        guard.resolve(&target_rel).map_err(|e| e.to_string())?;
        if plan.iter().any(|p| p.target_rel.eq_ignore_ascii_case(&target_rel)) {
            return Err(format!("{sub} appears twice in the accepted list; merge them or rename one."));
        }
        let exists = root.join(&target_rel).is_file();
        if exists && !item.allow_overwrite {
            return Err(format!(
                "{target_rel} already exists. Allow updating existing concepts or give {sub} another path."
            ));
        }
        plan.push(PlannedConcept {
            sub,
            target_rel,
            text: checked_text,
            source_rels: item.source_rels.iter().map(|r| r.replace('\\', "/").trim_matches('/').to_string()).collect(),
            merged: exists,
        });
    }

    // 2. Collect raw source notes actually cited by at least one accepted concept, and map each to its primary concept.
    let mut primary_target_for_source: BTreeMap<String, String> = BTreeMap::new();
    let mut source_bytes_map: BTreeMap<String, (Vec<u8>, Option<String>, String)> = BTreeMap::new();
    if accepted.archive_originals {
        for p in &plan {
            for src_rel in &p.source_rels {
                if src_rel.is_empty() || src_rel.eq_ignore_ascii_case(&p.target_rel) {
                    continue;
                }
                if !source_bytes_map.contains_key(src_rel) {
                    let abs = guard.resolve(src_rel).map_err(|e| e.to_string())?;
                    let bytes = files::read_note(root, src_rel).map_err(|e| e.to_string())?;
                    let text_str = std::str::from_utf8(&bytes).unwrap_or("");
                    let title = note_title(src_rel, text_str);
                    let modified = std::fs::metadata(&abs)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| rfc3339_utc(d.as_millis() as i64));
                    source_bytes_map.insert(src_rel.clone(), (bytes, modified, title));
                }
                primary_target_for_source.entry(src_rel.clone()).or_insert_with(|| p.target_rel.clone());
            }
        }
    }

    // 3. Ensure the bundle exists on disk.
    let bundle = ensure_bundle(root, &bundle_preview, today)?.rel;

    // 4. Plan incoming link rewrites BEFORE moving any raw source notes!
    let archived_set: HashSet<String> = primary_target_for_source.keys().cloned().collect();
    let mut all_auto_edits: Vec<LinkRewriteDto> = Vec::new();
    let mut all_ambiguous: Vec<LinkRewriteDto> = Vec::new();
    for (src_rel, target_rel) in &primary_target_for_source {
        let relink = plan_relink(root, src_rel, target_rel);
        for edit in relink.edits {
            // Skip rewriting inside notes that are themselves being archived into `references/originals/`.
            if archived_set.iter().any(|a| a.eq_ignore_ascii_case(&edit.src))
                || plan.iter().any(|p| p.target_rel.eq_ignore_ascii_case(&edit.src))
            {
                continue;
            }
            if edit.ambiguous {
                all_ambiguous.push(edit);
            } else if !all_auto_edits.iter().any(|e| e.id == edit.id) {
                all_auto_edits.push(edit);
            }
        }
    }

    // 5. Compute archive destinations & ensure every concept's `sources` points to the exact archived asset path.
    let mut archive_moves: Vec<(String, String, ArchiveSlot, Vec<u8>)> = Vec::new();
    let mut resource_for_source: HashMap<String, (String, String, Option<String>)> = HashMap::new();
    for (src_rel, (bytes, modified, title)) in &source_bytes_map {
        let (arch_rel, slot) = archive_slot_for(root, &bundle, src_rel, bytes);
        let resource = format!("/{}", &arch_rel[bundle.len() + 1..]);
        resource_for_source.insert(src_rel.clone(), (resource, title.clone(), modified.clone()));
        archive_moves.push((src_rel.clone(), arch_rel, slot, bytes.clone()));
    }

    // 6. Write concepts.
    let mut written_concepts = Vec::new();
    let mut log_entries = Vec::new();
    for mut p in plan {
        for src_rel in &p.source_rels {
            if let Some((resource, src_title, modified)) = resource_for_source.get(src_rel) {
                let src_id = slug_segment(&src_rel.trim_end_matches(".md").replace('/', "-"));
                p.text = attach_archived_source(&p.text, &src_id, src_title, resource, modified.as_deref());
            }
        }
        files::write_note(root, &p.target_rel, p.text.as_bytes()).map_err(|e| e.to_string())?;
        let title = fields(&p.text, now_ms)
            .title
            .unwrap_or_else(|| p.sub.trim_end_matches(".md").to_string());
        let verb = if p.merged { "Update" } else { "Creation" };
        let from = if p.source_rels.is_empty() {
            String::new()
        } else {
            let names: Vec<String> = p.source_rels.iter().map(|s| format!("`{s}`")).collect();
            format!(" from {}", names.join(", "))
        };
        log_entries.push(format!("* **{verb}**: [{title}]({}){from}, clustered with Jott.", p.sub.replace(' ', "%20")));
        written_concepts.push(p.target_rel);
    }

    // 7. Archive raw source notes into `<bundle>/references/originals/*.md.txt`.
    let mut archived_paths = Vec::new();
    for (src_rel, arch_rel, slot, _bytes) in archive_moves {
        match slot {
            ArchiveSlot::Fresh => {
                files::move_entry(root, &src_rel, &arch_rel).map_err(|e| e.to_string())?;
            }
            ArchiveSlot::IdenticalExisting => {
                let _ = files::delete_to_trash(root, &src_rel).map_err(|e| e.to_string())?;
            }
        }
        archived_paths.push(arch_rel);
    }

    // 8. Apply unambiguous incoming link rewrites across the vault.
    let relinked = if all_auto_edits.is_empty() {
        Vec::new()
    } else {
        apply_relink(root, &all_auto_edits).map_err(|e| e.to_string())?
    };

    append_log(root, &bundle, today, &log_entries)?;
    let indexes = refresh_indexes(root, &bundle)?;

    Ok(ClusterWritten {
        bundle,
        concepts: written_concepts,
        archived: archived_paths,
        relinked,
        ambiguous_links: all_ambiguous,
        indexes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::okf::routed_finish;
    use crate::okf::bundle::check_bundle;

    const NOW: i64 = 1_797_930_000_000; // 2026-12-22
    const TODAY: &str = "2026-12-22";

    #[test]
    fn single_note_filing_clusters_into_bundle_archives_original_rewrites_backlinks_and_passes_strict_check() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // Pre-seed one existing concept in `knowledge/projects/data-platform.md` so links stay inside the bundle.
        ensure_bundle(root, "knowledge", TODAY).unwrap();
        files::write_note(
            root,
            "knowledge/projects/data-platform.md",
            b"---\ntype: Project\ntitle: Data Platform\ndescription: Core data platform.\n---\n\n# Data Platform\n\nLakehouse.\n",
        )
        .unwrap();
        refresh_indexes(root, "knowledge").unwrap();

        let raw_call = "Call with Anna\ntalked about [[data-platform]], she wants a demo\n- [ ] send slides ^t-7f3a\n";
        files::write_note(root, "Call with Anna.md", raw_call.as_bytes()).unwrap();
        files::write_note(
            root,
            "Overview.md",
            b"# Overview\n\nSee [[Call with Anna]] and [notes](Call%20with%20Anna.md) for context.\n",
        )
        .unwrap();

        let vault_files = vec![
            "Call with Anna.md".to_string(),
            "Overview.md".to_string(),
            "knowledge/index.md".to_string(),
            "knowledge/log.md".to_string(),
            "knowledge/projects/data-platform.md".to_string(),
        ];
        let (_, existing) = build_route_context(root, "knowledge", "Call with Anna.md", raw_call, &[]);
        let model_reply = "---\npath: meetings/call-with-anna\ntype: Meeting Notes\ntitle: \"Call with Anna\"\ndescription: \"Call with Anna about the data platform demo.\"\ntags: [meeting, demo]\n---\n\n# Call with Anna\n\nTalked about [[data-platform]], she wants a demo.\n\n## Tasks\n\n- [ ] send slides ^t-7f3a\n";
        let routed = routed_finish(
            model_reply,
            raw_call,
            "qwen3",
            &rfc3339_utc(NOW - 60_000),
            "Call with Anna.md",
            "knowledge",
            &existing,
            &vault_files,
        )
        .unwrap();
        assert_eq!(routed.suggested_path, "meetings/call-with-anna.md");
        assert!(!routed.merges_existing);
        assert!(!routed.text.contains("\npath:"), "routing path is stripped from OKF frontmatter");
        assert!(routed.text.contains("[data-platform](../projects/data-platform.md)"));

        let outcome = file_into_bundle(
            root,
            &FileIntoBundleRequest {
                source_rel: "Call with Anna.md".into(),
                original: raw_call.into(),
                bundle: "knowledge".into(),
                concept_path: routed.suggested_path.clone(),
                draft_rel: Some("knowledge/meetings/call-with-anna.md".into()),
                text: routed.text,
                reviewer: Some("crute".into()),
                allow_overwrite: false,
                archive_original: true,
            },
            TODAY,
            NOW,
        )
        .unwrap();

        assert_eq!(outcome.concept_rel, "knowledge/meetings/call-with-anna.md");
        assert_eq!(outcome.archived_to.as_deref(), Some("knowledge/references/originals/call-with-anna.md.txt"));
        assert_eq!(outcome.relinked, vec!["Overview.md"]);
        assert!(!root.join("Call with Anna.md").exists(), "raw duplicate removed from active tree");
        assert_eq!(
            std::fs::read_to_string(root.join("knowledge/references/originals/call-with-anna.md.txt")).unwrap(),
            raw_call,
            "exact raw bytes preserved in references/originals/"
        );

        let overview_after = std::fs::read_to_string(root.join("Overview.md")).unwrap();
        assert!(
            overview_after.contains("[[call-with-anna]]") || overview_after.contains("[[knowledge/meetings/call-with-anna]]"),
            "wikilink updated: {overview_after}"
        );
        assert!(
            overview_after.contains("(knowledge/meetings/call-with-anna.md)"),
            "standard markdown link updated: {overview_after}"
        );

        let filed_text = std::fs::read_to_string(root.join("knowledge/meetings/call-with-anna.md")).unwrap();
        let parsed = fields(&filed_text, NOW);
        assert_eq!(parsed.tier, "human-reviewed");
        assert_eq!(parsed.sources.len(), 1);
        assert_eq!(parsed.sources[0].resource, "/references/originals/call-with-anna.md.txt");
        assert!(filed_text.contains("- [ ] send slides ^t-7f3a"));

        // Every file in the bundle, including generated sub-indexes and log.md, passes strict validation.
        let report = check_bundle(root, "knowledge", NOW).unwrap();
        assert_eq!((report.errors, report.warnings), (0, 0), "findings: {:?}", report.findings);
        assert_eq!(report.concepts, 2);
    }

    #[test]
    fn merging_into_existing_concept_requires_consent_and_preserves_prior_verification_history() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        ensure_bundle(root, "knowledge", TODAY).unwrap();
        let existing_doc = "---\ntype: Project\ntitle: Data Platform\ndescription: Core platform.\ngenerated: { by: \"human:ana\", at: \"2026-12-01T09:00:00Z\" }\nverified: { by: \"human:ana\", at: \"2026-12-01T10:00:00Z\" }\n---\n\n# Data Platform\n\nInitial scope.\n";
        files::write_note(root, "knowledge/projects/data-platform.md", existing_doc.as_bytes()).unwrap();

        let note = "Data Platform update: Q1 milestone is 2027-03-15.";
        files::write_note(root, "dp-update.md", note.as_bytes()).unwrap();

        let (ctx, existing_map) = build_route_context(root, "knowledge", "dp-update.md", note, &[]);
        assert_eq!(ctx.related.len(), 1, "lexical overlap surfaces existing concept for merging");

        let reply = "---\npath: projects/data-platform.md\ntype: Project\ntitle: Data Platform\ndescription: Core platform and Q1 milestone.\n---\n\n# Data Platform\n\nInitial scope.\n\nQ1 milestone is 2027-03-15.\n";
        let routed = routed_finish(
            reply,
            note,
            "qwen3",
            "2026-12-22T12:00:00Z",
            "dp-update.md",
            "knowledge",
            &existing_map,
            &[],
        )
        .unwrap();
        assert!(routed.merges_existing);

        // Without allow_overwrite, overwriting an existing concept is refused.
        let refused = file_into_bundle(
            root,
            &FileIntoBundleRequest {
                source_rel: "dp-update.md".into(),
                original: note.into(),
                bundle: "knowledge".into(),
                concept_path: "projects/data-platform.md".into(),
                draft_rel: None,
                text: routed.text.clone(),
                reviewer: None,
                allow_overwrite: false,
                archive_original: true,
            },
            TODAY,
            NOW,
        );
        assert!(refused.is_err());

        // With allow_overwrite, merges cleanly and keeps ana's earlier verification as pre-change history.
        let merged = file_into_bundle(
            root,
            &FileIntoBundleRequest {
                source_rel: "dp-update.md".into(),
                original: note.into(),
                bundle: "knowledge".into(),
                concept_path: "projects/data-platform.md".into(),
                draft_rel: None,
                text: routed.text,
                reviewer: None,
                allow_overwrite: true,
                archive_original: true,
            },
            TODAY,
            NOW,
        )
        .unwrap();
        assert!(merged.merged);
        let after = std::fs::read_to_string(root.join("knowledge/projects/data-platform.md")).unwrap();
        let f = fields(&after, NOW);
        assert_eq!(f.tier, "unverified", "model merged new text without a fresh human review");
        assert!(f.reviewed_before_change, "ana's earlier review is preserved as history");
        assert_eq!(f.sources.len(), 1);
        let report = check_bundle(root, "knowledge", NOW).unwrap();
        assert_eq!((report.errors, report.warnings), (0, 0), "findings: {:?}", report.findings);
    }

    #[test]
    fn batch_clustering_flags_today_daily_archives_only_cited_notes_and_passes_strict_check() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        files::write_note(root, "note-a.md", b"# Alpha\n\nLatency target is 45 ms.\n").unwrap();
        files::write_note(root, "note-b.md", b"# Alpha rollout\n\nRollout starts in Berlin.\n").unwrap();
        files::write_note(root, "keep-me.md", b"# Unrelated scratch\n\nBuy milk.\n").unwrap();
        files::write_note(root, "daily/2026-12-22.md", b"# Tuesday\n\n- [ ] finish spec ^t-1111\n").unwrap();
        files::write_note(root, "IndexNote.md", b"Links to [[note-a]].\n").unwrap();

        let loose = loose_notes(root, TODAY);
        let daily_row = loose.iter().find(|n| n.rel == "daily/2026-12-22.md").unwrap();
        assert!(daily_row.is_today_daily);
        assert!(!loose.iter().find(|n| n.rel == "note-a.md").unwrap().is_today_daily);

        let prepared = prepare_cluster(
            root,
            &ClusterRequest {
                bundle: "knowledge".into(),
                rels: vec!["note-a.md".into(), "note-b.md".into(), "keep-me.md".into()],
            },
        )
        .unwrap();

        let json_reply = Reply {
            text: serde_json::json!({
                "concepts": [{
                    "path": "projects/alpha",
                    "type": "Project",
                    "title": "Alpha",
                    "description": "Alpha latency target and Berlin rollout.",
                    "tags": ["alpha", "ops"],
                    "status": "draft",
                    "source_ids": ["note-a", "note-b"],
                    "body": "# Alpha\n\nLatency target is 45 ms.[^note-a] Rollout starts in Berlin.[^note-b]"
                }]
            })
            .to_string(),
            tool_calls: vec![],
            finish_reason: Some("stop".into()),
        };

        let proposal = finish_cluster_proposal(&prepared, &[json_reply], "qwen3", "2026-12-22T14:00:00Z");
        assert_eq!(proposal.concepts.len(), 1);
        assert!(proposal.concepts[0].grounding.is_empty(), "45 is grounded in note-a");
        assert_eq!(proposal.concepts[0].source_rels, vec!["note-a.md", "note-b.md"]);

        let written = write_cluster(
            root,
            &AcceptedCluster {
                bundle: "knowledge".into(),
                concepts: vec![AcceptedClusterConcept {
                    path: proposal.concepts[0].path.clone(),
                    text: proposal.concepts[0].text.clone(),
                    source_rels: proposal.concepts[0].source_rels.clone(),
                    allow_overwrite: false,
                }],
                archive_originals: true,
                reviewer: None,
            },
            TODAY,
            NOW,
        )
        .unwrap();

        assert_eq!(written.concepts, vec!["knowledge/projects/alpha.md"]);
        assert_eq!(written.archived.len(), 2);
        assert!(!root.join("note-a.md").exists());
        assert!(!root.join("note-b.md").exists());
        assert!(root.join("keep-me.md").exists(), "uncited note is never archived");
        assert_eq!(written.relinked, vec!["IndexNote.md"]);
        let index_note = std::fs::read_to_string(root.join("IndexNote.md")).unwrap();
        assert!(index_note.contains("alpha"), "relinked to clustered concept: {index_note}");

        let report = check_bundle(root, "knowledge", NOW).unwrap();
        assert_eq!((report.errors, report.warnings), (0, 0), "findings: {:?}", report.findings);
    }
}
