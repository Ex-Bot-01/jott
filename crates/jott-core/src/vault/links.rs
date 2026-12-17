//! Vault link graph inspection and safe link rewriting across renames and moves.
//!
//! When `np` has scanned the vault, `links.list` supplies the authoritative resolved and unresolved prose edges;
//! when `np` has not run yet (or is absent), the local resolver applies the same ladder — exact path, case-folded
//! path, unique basename, and never guessing an ambiguous basename — so backlinks, dead-link inspection, and
//! rename/move link rewriting stay available at all times.

use crate::np::LinksAnswer;
use crate::vault::files::{read_note_with, write_note, FileError, PathGuard};
use crate::vault::images::resolve_relative_in_vault;
use crate::vault::stamps::Stamps;
use crate::vault::walk::{note_rels, walk, EntryKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinkDto {
    pub src: String,
    pub line: u32,
    pub kind: String,
    pub target: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutgoingLinkDto {
    pub dst: Option<String>,
    pub line: u32,
    pub kind: String,
    pub target: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnresolvedLinkDto {
    pub src: String,
    pub line: u32,
    pub kind: String,
    pub target: String,
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteLinksViewDto {
    pub indexed: bool,
    pub incoming: Vec<BacklinkDto>,
    pub outgoing: Vec<OutgoingLinkDto>,
    pub unresolved: Vec<UnresolvedLinkDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkRewriteDto {
    /// Stable identifier for UI selection (`src:line:col`).
    pub id: String,
    /// Note path where the edit will be written *after* the rename/move completes.
    pub src: String,
    /// 1-based line number in `src`.
    pub line: u32,
    /// 0-based byte offset within that line (excluding line ending).
    pub col_start: usize,
    pub col_end: usize,
    /// Full link expression before rewriting, e.g. `[[old-name|Alias]]` or `[text](old.md#sec)`.
    pub before: String,
    /// Full link expression after rewriting.
    pub after: String,
    /// True when the written target was an ambiguous bare basename shared by multiple notes — never auto-applied
    /// by "Update all", only offered for one-by-one human review.
    pub ambiguous: bool,
    /// Current line preview for the review card.
    pub snippet: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkPlanDto {
    pub from: String,
    pub to: String,
    pub edits: Vec<LinkRewriteDto>,
}

#[derive(Debug, Clone)]
struct ParsedSpan {
    line: u32,
    col_start: usize,
    col_end: usize,
    kind: &'static str, // "wiki" | "md" | "image"
    full: String,
    /// Core path/name before `|alias`, `#heading`, `^block`.
    core_target: String,
    /// Suffix starting with `#` or `^` (for both wiki and md), before `|alias` or title.
    fragment: String,
    /// For wikilinks: `|alias` including leading `|`.
    wiki_alias: String,
    /// For markdown links: `[label]` or `![alt]` prefix before `(`, e.g. `[See]` or `![Diagram]`.
    md_prefix: String,
    /// Whether the markdown destination was wrapped in `<...>`.
    md_angled: bool,
    /// Optional title part in markdown links, including leading space, e.g. ` "Title"`.
    md_title: String,
}

fn is_external_url(target: &str) -> bool {
    let t = target.trim();
    if t.starts_with("//") || t.starts_with('#') || t.starts_with('^') {
        return true;
    }
    if let Some(idx) = t.find(':') {
        if idx > 0 {
            let scheme = &t[..idx];
            return scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        }
    }
    false
}

fn split_fragment(raw: &str) -> (&str, &str) {
    let cut = raw.find(['#', '^']);
    match cut {
        Some(i) => (&raw[..i], &raw[i..]),
        None => (raw, ""),
    }
}

fn parse_line_links(line_text: &str, line_no: u32) -> Vec<ParsedSpan> {
    let mut spans = Vec::new();
    let bytes = line_text.as_bytes();
    let mut i = 0usize;
    let mut in_code = false;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if in_code {
            i += 1;
            continue;
        }

        // Wikilink `[[...]]`
        if i + 1 < bytes.len() && bytes[i] == b'[' && bytes[i + 1] == b'[' {
            if let Some(rel_end) = line_text[i + 2..].find("]]") {
                let end = i + 2 + rel_end + 2;
                let inner = &line_text[i + 2..i + 2 + rel_end];
                if !inner.is_empty() && !inner.contains('\n') {
                    let (before_alias, wiki_alias) = match inner.find('|') {
                        Some(p) => (&inner[..p], inner[p..].to_string()),
                        None => (inner, String::new()),
                    };
                    let (core, frag) = split_fragment(before_alias.trim());
                    let core = core.trim();
                    if !core.is_empty() && !is_external_url(core) {
                        spans.push(ParsedSpan {
                            line: line_no,
                            col_start: i,
                            col_end: end,
                            kind: "wiki",
                            full: line_text[i..end].to_string(),
                            core_target: core.to_string(),
                            fragment: frag.to_string(),
                            wiki_alias,
                            md_prefix: String::new(),
                            md_angled: false,
                            md_title: String::new(),
                        });
                    }
                }
                i = end;
                continue;
            }
        }

        // Markdown link `[label](dest)` or image `![alt](dest)`
        let is_img = bytes[i] == b'!' && i + 1 < bytes.len() && bytes[i + 1] == b'[';
        if is_img || bytes[i] == b'[' {
            let bracket_open = if is_img { i + 1 } else { i };
            // Skip `[[` already handled above
            if bracket_open + 1 < bytes.len() && bytes[bracket_open + 1] != b'[' {
                if let Some(close_rel) = find_closing_bracket(&line_text[bracket_open + 1..]) {
                    let bracket_close = bracket_open + 1 + close_rel;
                    if bracket_close + 1 < bytes.len() && bytes[bracket_close + 1] == b'(' {
                        let paren_open = bracket_close + 1;
                        if let Some(paren_rel) = find_closing_paren(&line_text[paren_open + 1..]) {
                            let end = paren_open + 1 + paren_rel + 1;
                            let raw_inside = &line_text[paren_open + 1..paren_open + 1 + paren_rel];
                            let trimmed = raw_inside.trim();
                            let (dest_part, md_angled, md_title) = if let Some(rest) = trimmed.strip_prefix('<') {
                                if let Some(gt) = rest.find('>') {
                                    (&rest[..gt], true, rest[gt + 1..].to_string())
                                } else {
                                    (trimmed, false, String::new())
                                }
                            } else {
                                match trimmed.find(char::is_whitespace) {
                                    Some(ws) => (&trimmed[..ws], false, trimmed[ws..].to_string()),
                                    None => (trimmed, false, String::new()),
                                }
                            };
                            let decoded_dest = percent_decode_spaces(dest_part);
                            let (core, frag) = split_fragment(decoded_dest.trim());
                            let core = core.trim();
                            if !core.is_empty() && !is_external_url(core) {
                                spans.push(ParsedSpan {
                                    line: line_no,
                                    col_start: i,
                                    col_end: end,
                                    kind: if is_img { "image" } else { "md" },
                                    full: line_text[i..end].to_string(),
                                    core_target: core.to_string(),
                                    fragment: frag.to_string(),
                                    wiki_alias: String::new(),
                                    md_prefix: line_text[i..paren_open].to_string(),
                                    md_angled,
                                    md_title,
                                });
                            }
                            i = end;
                            continue;
                        }
                    }
                }
            }
        }

        i += line_text[i..].chars().next().map(char::len_utf8).unwrap_or(1);
    }

    spans
}

fn find_closing_bracket(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                if depth == 0 {
                    return Some(idx);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

fn find_closing_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return Some(idx);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

fn percent_decode_spaces(s: &str) -> String {
    s.replace("%20", " ")
}

fn parse_note_links(text: &str) -> Vec<ParsedSpan> {
    let fm_end = crate::render::frontmatter_end(text);
    let mut spans = Vec::new();
    let mut in_fence = false;
    let mut byte_pos = 0usize;
    let mut line_no = 0u32;

    for raw_line in text.split_inclusive('\n') {
        line_no += 1;
        let line_start = byte_pos;
        byte_pos += raw_line.len();
        if line_start < fm_end {
            continue;
        }
        let line_text = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line_text.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        spans.extend(parse_line_links(line_text, line_no));
    }
    spans
}

struct CorpusLookup {
    exact: BTreeMap<String, String>,
    folded: BTreeMap<String, Vec<String>>,
    by_basename: BTreeMap<String, Vec<String>>,
    by_stem: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolution {
    Resolved(String),
    Ambiguous(Vec<String>),
    Missing,
}

impl CorpusLookup {
    fn from_rels(rels: impl IntoIterator<Item = String>) -> Self {
        let mut exact = BTreeMap::new();
        let mut folded: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut by_basename: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut by_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for rel in rels {
            exact.insert(rel.clone(), rel.clone());
            folded.entry(rel.to_lowercase()).or_default().push(rel.clone());
            let base = rel.rsplit('/').next().unwrap_or(&rel);
            by_basename.entry(base.to_lowercase()).or_default().push(rel.clone());
            if let Some((stem, _ext)) = base.rsplit_once('.') {
                if !stem.is_empty() {
                    by_stem.entry(stem.to_lowercase()).or_default().push(rel.clone());
                }
            }
        }

        Self { exact, folded, by_basename, by_stem }
    }

    fn resolve(&self, from_note: &str, kind: &str, raw_target: &str) -> Resolution {
        let normalized = raw_target.trim().replace('\\', "/");
        if normalized.is_empty() {
            return Resolution::Missing;
        }

        // 1. Relative to `from_note` (especially for standard Markdown `[x](rel)` and `![alt](img)`).
        if let Some(rel_candidate) = resolve_relative_in_vault(from_note, &normalized) {
            if let Some(hit) = self.exact.get(&rel_candidate) {
                return Resolution::Resolved(hit.clone());
            }
            if let Some(hits) = self.folded.get(&rel_candidate.to_lowercase()) {
                if hits.len() == 1 {
                    return Resolution::Resolved(hits[0].clone());
                } else if hits.len() > 1 {
                    return Resolution::Ambiguous(hits.clone());
                }
            }
            if !rel_candidate.to_lowercase().ends_with(".md") && kind != "image" {
                let with_md = format!("{rel_candidate}.md");
                if let Some(hit) = self.exact.get(&with_md) {
                    return Resolution::Resolved(hit.clone());
                }
                if let Some(hits) = self.folded.get(&with_md.to_lowercase()) {
                    if hits.len() == 1 {
                        return Resolution::Resolved(hits[0].clone());
                    } else if hits.len() > 1 {
                        return Resolution::Ambiguous(hits.clone());
                    }
                }
            }
        }

        // 2. Vault-root path (exact or case-folded, with or without `.md`).
        let clean = normalized.trim_start_matches("./");
        for candidate in [clean.to_string(), format!("{clean}.md")] {
            if let Some(hit) = self.exact.get(&candidate) {
                return Resolution::Resolved(hit.clone());
            }
            if let Some(hits) = self.folded.get(&candidate.to_lowercase()) {
                if hits.len() == 1 {
                    return Resolution::Resolved(hits[0].clone());
                } else if hits.len() > 1 {
                    return Resolution::Ambiguous(hits.clone());
                }
            }
        }

        // 3. Bare basename (only when no `/` was written — `folder/missing` must never guess another folder!).
        if !clean.contains('/') {
            let lower = clean.to_lowercase();
            if let Some(hits) = self.by_basename.get(&lower) {
                if hits.len() == 1 {
                    return Resolution::Resolved(hits[0].clone());
                } else if hits.len() > 1 {
                    return Resolution::Ambiguous(hits.clone());
                }
            }
            if kind != "image" {
                let stem_key = lower.strip_suffix(".md").unwrap_or(&lower);
                if let Some(hits) = self.by_stem.get(stem_key) {
                    if hits.len() == 1 {
                        return Resolution::Resolved(hits[0].clone());
                    } else if hits.len() > 1 {
                        return Resolution::Ambiguous(hits.clone());
                    }
                }
            }
        }

        Resolution::Missing
    }
}

fn line_snippet(guard: &PathGuard, rel: &str, line_1_based: u32) -> String {
    let Ok(bytes) = read_note_with(guard, rel) else { return String::new() };
    let Ok(text) = std::str::from_utf8(&bytes) else { return String::new() };
    text.lines()
        .nth(line_1_based.saturating_sub(1) as usize)
        .map(|l| l.trim().chars().take(180).collect())
        .unwrap_or_default()
}

/// Build the link view for `rel` (incoming backlinks, outgoing links, and vault-wide unresolved links).
/// Uses `np_links` + `np_vault_unresolved` when `np` has indexed the vault; otherwise computes locally.
pub fn build_links_view(
    root: &Path,
    rel: Option<&str>,
    np_scoped: Option<LinksAnswer>,
    np_all: Option<LinksAnswer>,
) -> NoteLinksViewDto {
    let guard = PathGuard::new(root);

    if let Some(scoped) = np_scoped.filter(|a| a.indexed) {
        let mut incoming = Vec::new();
        let mut outgoing = Vec::new();

        if let Some(subject) = rel {
            for edge in &scoped.edges {
                if edge.dst == subject && edge.src != subject {
                    incoming.push(BacklinkDto {
                        snippet: line_snippet(&guard, &edge.src, edge.line),
                        src: edge.src.clone(),
                        line: edge.line,
                        kind: edge.kind.clone(),
                        target: edge.target.clone(),
                    });
                }
                if edge.src == subject {
                    outgoing.push(OutgoingLinkDto {
                        dst: Some(edge.dst.clone()),
                        line: edge.line,
                        kind: edge.kind.clone(),
                        target: edge.target.clone(),
                    });
                }
            }
            for dead in &scoped.unresolved {
                if dead.src == subject {
                    outgoing.push(OutgoingLinkDto {
                        dst: None,
                        line: dead.line,
                        kind: dead.kind.clone(),
                        target: dead.target.clone(),
                    });
                }
            }
            outgoing.sort_by_key(|o| o.line);
        }

        let unresolved_source = np_all.filter(|a| a.indexed).unwrap_or(scoped);
        let unresolved = unresolved_source
            .unresolved
            .into_iter()
            .map(|u| UnresolvedLinkDto {
                snippet: line_snippet(&guard, &u.src, u.line),
                src: u.src,
                line: u.line,
                kind: u.kind,
                target: u.target,
            })
            .collect();

        return NoteLinksViewDto {
            indexed: true,
            incoming,
            outgoing,
            unresolved,
        };
    }

    // Local fallback when np is absent or has not scanned this vault yet.
    let stamps = Stamps::empty(root);
    let entries = walk(root, &stamps).unwrap_or_default();
    let all_files: Vec<String> = entries
        .iter()
        .filter(|e| matches!(e.kind, EntryKind::Note | EntryKind::Image | EntryKind::Attachment))
        .map(|e| e.rel.clone())
        .collect();
    let note_files: Vec<String> = note_rels(root).unwrap_or_default();
    let lookup = CorpusLookup::from_rels(all_files);

    let mut incoming = Vec::new();
    let mut outgoing = Vec::new();
    let mut unresolved = Vec::new();

    for src in &note_files {
        let Ok(bytes) = read_note_with(&guard, src) else { continue };
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        for span in parse_note_links(text) {
            let res = lookup.resolve(src, span.kind, &span.core_target);
            let snippet = lines
                .get(span.line.saturating_sub(1) as usize)
                .map(|l| l.trim().chars().take(180).collect())
                .unwrap_or_default();
            match res {
                Resolution::Resolved(dst) => {
                    if Some(dst.as_str()) == rel && src != &dst {
                        incoming.push(BacklinkDto {
                            src: src.clone(),
                            line: span.line,
                            kind: span.kind.to_string(),
                            target: span.core_target.clone(),
                            snippet,
                        });
                    }
                    if Some(src.as_str()) == rel && span.kind != "image" {
                        outgoing.push(OutgoingLinkDto {
                            dst: Some(dst),
                            line: span.line,
                            kind: span.kind.to_string(),
                            target: span.core_target.clone(),
                        });
                    }
                }
                Resolution::Ambiguous(_) | Resolution::Missing => {
                    if span.kind != "image" {
                        if Some(src.as_str()) == rel {
                            outgoing.push(OutgoingLinkDto {
                                dst: None,
                                line: span.line,
                                kind: span.kind.to_string(),
                                target: span.core_target.clone(),
                            });
                        }
                        unresolved.push(UnresolvedLinkDto {
                            src: src.clone(),
                            line: span.line,
                            kind: span.kind.to_string(),
                            target: span.core_target.clone(),
                            snippet,
                        });
                    }
                }
            }
        }
    }

    NoteLinksViewDto {
        indexed: false,
        incoming,
        outgoing,
        unresolved,
    }
}

/// Compute a relative link path from `from_note` to `to_target` (both vault-relative with `/`).
pub fn relative_path_between(from_note: &str, to_target: &str) -> String {
    let from_dir: Vec<&str> = match from_note.rfind('/') {
        Some(idx) => from_note[..idx].split('/').filter(|s| !s.is_empty()).collect(),
        None => Vec::new(),
    };
    let to_parts: Vec<&str> = to_target.split('/').filter(|s| !s.is_empty()).collect();
    if to_parts.is_empty() {
        return to_target.to_string();
    }
    let to_dir = &to_parts[..to_parts.len() - 1];
    let file_name = to_parts[to_parts.len() - 1];

    let common = from_dir
        .iter()
        .zip(to_dir.iter())
        .take_while(|(a, b)| a == b)
        .count();

    let mut rel_parts: Vec<&str> = vec![".."; from_dir.len().saturating_sub(common)];
    for seg in &to_dir[common..] {
        rel_parts.push(seg);
    }
    rel_parts.push(file_name);
    rel_parts.join("/")
}

fn format_md_dest(rel_path: &str, angled: bool) -> String {
    if angled {
        format!("<{rel_path}>")
    } else if rel_path.contains(' ') {
        rel_path.replace(' ', "%20")
    } else {
        rel_path.to_string()
    }
}

fn moved_path(path: &str, from: &str, to: &str) -> Option<String> {
    let clean_from = from.trim_matches('/');
    let clean_to = to.trim_matches('/');
    if path == clean_from {
        return Some(clean_to.to_string());
    }
    let prefix = format!("{clean_from}/");
    path.strip_prefix(&prefix).map(|rest| format!("{clean_to}/{rest}"))
}

/// Plan every link rewrite needed if `from` is renamed or moved to `to`.
///
/// Must be called **before** moving `from` on disk so the current vault corpus can be read cleanly; the returned
/// `src` paths are already mapped to their post-move locations so `apply_relink` can run right after the move.
pub fn plan_relink(root: &Path, from: &str, to: &str) -> RelinkPlanDto {
    let clean_from = from.replace('\\', "/").trim_matches('/').to_string();
    let clean_to = to.replace('\\', "/").trim_matches('/').to_string();
    if clean_from.is_empty() || clean_to.is_empty() || clean_from == clean_to {
        return RelinkPlanDto { from: clean_from, to: clean_to, edits: Vec::new() };
    }

    let guard = PathGuard::new(root);
    let stamps = Stamps::empty(root);
    let entries = walk(root, &stamps).unwrap_or_default();
    let all_before: Vec<String> = entries
        .iter()
        .filter(|e| matches!(e.kind, EntryKind::Note | EntryKind::Image | EntryKind::Attachment))
        .map(|e| e.rel.clone())
        .collect();
    let all_after: Vec<String> = all_before
        .iter()
        .map(|p| moved_path(p, &clean_from, &clean_to).unwrap_or_else(|| p.clone()))
        .collect();

    let lookup_before = CorpusLookup::from_rels(all_before);
    let lookup_after = CorpusLookup::from_rels(all_after);
    let notes_before = note_rels(root).unwrap_or_default();

    let mut edits = Vec::new();

    for src_before in &notes_before {
        let Ok(bytes) = read_note_with(&guard, src_before) else { continue };
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        let src_after = moved_path(src_before, &clean_from, &clean_to).unwrap_or_else(|| src_before.clone());
        let src_moved = src_after != *src_before;

        for span in parse_note_links(text) {
            let res_before = lookup_before.resolve(src_before, span.kind, &span.core_target);
            let snippet = lines
                .get(span.line.saturating_sub(1) as usize)
                .map(|l| l.trim().chars().take(180).collect())
                .unwrap_or_default();

            match res_before {
                Resolution::Resolved(dst_before) => {
                    let dst_after = moved_path(&dst_before, &clean_from, &clean_to).unwrap_or_else(|| dst_before.clone());
                    let dst_moved = dst_after != dst_before;
                    if !src_moved && !dst_moved {
                        continue;
                    }

                    let after = if span.kind == "wiki" {
                        if !dst_moved {
                            continue;
                        }
                        let had_md = span.core_target.to_lowercase().ends_with(".md");
                        let strip_md = |s: &str| {
                            if had_md {
                                s.to_string()
                            } else {
                                s.strip_suffix(".md").unwrap_or(s).to_string()
                            }
                        };
                        let new_base = dst_after.rsplit('/').next().unwrap_or(&dst_after);
                        let new_stem = strip_md(new_base);
                        let wrote_bare = !span.core_target.contains('/') && !span.core_target.contains('\\');
                        let still_unique_bare = matches!(
                            lookup_after.resolve(&src_after, "wiki", &new_stem),
                            Resolution::Resolved(ref r) if r == &dst_after
                        );
                        let new_core = if wrote_bare && still_unique_bare {
                            new_stem
                        } else {
                            strip_md(&dst_after)
                        };
                        format!("[[{}{}{}]]", new_core, span.fragment, span.wiki_alias)
                    } else {
                        // Standard markdown link or image: recompute relative path if either end moved (unless a
                        // vault-root path resolves identically, we still keep clean relative links).
                        let rel_target = relative_path_between(&src_after, &dst_after);
                        let formatted = format_md_dest(&rel_target, span.md_angled);
                        format!("{}({}{}{})", span.md_prefix, formatted, span.fragment, span.md_title)
                    };

                    if after != span.full {
                        edits.push(LinkRewriteDto {
                            id: format!("{}:{}:{}", src_after, span.line, span.col_start),
                            src: src_after.clone(),
                            line: span.line,
                            col_start: span.col_start,
                            col_end: span.col_end,
                            before: span.full,
                            after,
                            ambiguous: false,
                            snippet,
                        });
                    }
                }
                Resolution::Ambiguous(candidates) => {
                    // Decision 9: ambiguous bare basenames never get guessed automatically; if one of the candidates
                    // is moving, offer a qualified rewrite on the one-by-one human review list!
                    if let Some(matching_before) = candidates
                        .iter()
                        .find(|c| moved_path(c, &clean_from, &clean_to).is_some())
                    {
                        let dst_after = moved_path(matching_before, &clean_from, &clean_to).unwrap();
                        let after = if span.kind == "wiki" {
                            let core = dst_after.strip_suffix(".md").unwrap_or(&dst_after);
                            format!("[[{}{}{}]]", core, span.fragment, span.wiki_alias)
                        } else {
                            let rel_target = relative_path_between(&src_after, &dst_after);
                            let formatted = format_md_dest(&rel_target, span.md_angled);
                            format!("{}({}{}{})", span.md_prefix, formatted, span.fragment, span.md_title)
                        };
                        if after != span.full {
                            edits.push(LinkRewriteDto {
                                id: format!("{}:{}:{}", src_after, span.line, span.col_start),
                                src: src_after.clone(),
                                line: span.line,
                                col_start: span.col_start,
                                col_end: span.col_end,
                                before: span.full,
                                after,
                                ambiguous: true,
                                snippet,
                            });
                        }
                    }
                }
                Resolution::Missing => {}
            }
        }
    }

    RelinkPlanDto {
        from: clean_from,
        to: clean_to,
        edits,
    }
}

/// Apply approved link rewrites, preserving exact line endings (CRLF vs LF) of every touched file.
/// Returns the paths of the notes that were modified.
pub fn apply_relink(root: &Path, edits: &[LinkRewriteDto]) -> Result<Vec<String>, FileError> {
    let guard = PathGuard::new(root);
    let mut by_file: BTreeMap<&str, Vec<&LinkRewriteDto>> = BTreeMap::new();
    for edit in edits {
        by_file.entry(edit.src.as_str()).or_default().push(edit);
    }

    let mut touched = Vec::new();
    for (rel, mut file_edits) in by_file {
        let bytes = read_note_with(&guard, rel)?;
        let Ok(text) = std::str::from_utf8(&bytes) else { continue };

        // Apply from bottom to top, right to left on each line so column offsets remain valid.
        file_edits.sort_by(|a, b| b.line.cmp(&a.line).then_with(|| b.col_start.cmp(&a.col_start)));

        let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
        let mut changed = false;

        for edit in file_edits {
            let idx = edit.line.saturating_sub(1) as usize;
            let Some(raw_line) = lines.get_mut(idx) else { continue };
            let ending_len = if raw_line.ends_with("\r\n") {
                2
            } else if raw_line.ends_with('\n') || raw_line.ends_with('\r') {
                1
            } else {
                0
            };
            let content_len = raw_line.len() - ending_len;
            let ending = raw_line[content_len..].to_string();
            let content = &raw_line[..content_len];

            if edit.col_end <= content.len()
                && content.is_char_boundary(edit.col_start)
                && content.is_char_boundary(edit.col_end)
                && content[edit.col_start..edit.col_end] == edit.before
            {
                let mut updated = String::with_capacity(content.len() + edit.after.len());
                updated.push_str(&content[..edit.col_start]);
                updated.push_str(&edit.after);
                updated.push_str(&content[edit.col_end..]);
                updated.push_str(&ending);
                *raw_line = updated;
                changed = true;
            }
        }

        if changed {
            let joined = lines.concat();
            write_note(root, rel, joined.as_bytes())?;
            touched.push(rel.to_string());
        }
    }

    Ok(touched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_incoming_and_outgoing_links_across_move_and_flags_ambiguous_basenames() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // Two notes share the basename `plan.md` so `[[plan]]` is ambiguous!
        write_note(root, "work/plan.md", b"# Work plan\r\nSee [budget](../finance/budget.md#q3).\r\n").unwrap();
        write_note(root, "home/plan.md", b"# Home plan\n").unwrap();
        write_note(root, "finance/budget.md", b"# Budget\nLinked from [[work/plan|Work]] and [md](../work/plan.md#top) and ambiguous [[plan]].\n").unwrap();

        let plan = plan_relink(root, "work/plan.md", "archive/2026/work-plan.md");
        assert_eq!(plan.edits.len(), 4, "1 outgoing + 2 unambiguous incoming + 1 ambiguous: {:#?}", plan.edits);

        let unambiguous: Vec<LinkRewriteDto> = plan.edits.iter().filter(|e| !e.ambiguous).cloned().collect();
        let ambiguous: Vec<&LinkRewriteDto> = plan.edits.iter().filter(|e| e.ambiguous).collect();
        assert_eq!(unambiguous.len(), 3);
        assert_eq!(ambiguous.len(), 1);
        assert_eq!(ambiguous[0].before, "[[plan]]");
        assert_eq!(ambiguous[0].after, "[[archive/2026/work-plan]]");

        crate::vault::files::move_entry(root, "work/plan.md", "archive/2026/work-plan.md").unwrap();
        let touched = apply_relink(root, &unambiguous).unwrap();
        assert_eq!(touched, vec!["archive/2026/work-plan.md", "finance/budget.md"]);

        let moved_bytes = std::fs::read(root.join("archive/2026/work-plan.md")).unwrap();
        assert_eq!(
            std::str::from_utf8(&moved_bytes).unwrap(),
            "# Work plan\r\nSee [budget](../../finance/budget.md#q3).\r\n",
            "CRLF preserved and outgoing relative link recalculated"
        );

        let budget_text = std::fs::read_to_string(root.join("finance/budget.md")).unwrap();
        assert_eq!(
            budget_text,
            "# Budget\nLinked from [[archive/2026/work-plan|Work]] and [md](../archive/2026/work-plan.md#top) and ambiguous [[plan]].\n",
            "unambiguous wiki + md links updated while ambiguous [[plan]] stayed untouched"
        );
    }

    #[test]
    fn local_links_view_lists_backlinks_outgoing_and_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_note(root, "a.md", b"Links to [[b]] and [[missing]].\n").unwrap();
        write_note(root, "b.md", b"# B\nBack to [A](a.md).\n").unwrap();

        let view = build_links_view(root, Some("b.md"), None, None);
        assert!(!view.indexed);
        assert_eq!(view.incoming.len(), 1);
        assert_eq!(view.incoming[0].src, "a.md");
        assert_eq!(view.outgoing.len(), 1);
        assert_eq!(view.outgoing[0].dst.as_deref(), Some("a.md"));
        assert_eq!(view.unresolved.len(), 1);
        assert_eq!(view.unresolved[0].target, "missing");
    }
}
