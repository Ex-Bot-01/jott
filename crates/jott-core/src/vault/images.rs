//! Vault images and tags: saving dropped or pasted images into `assets/`, reading raster images safely inside the
//! vault boundary for inline preview, and indexing image captions and `#tags` so search can find both before any
//! vector model has run.

use crate::hashes::sha256_hex;
use crate::vault::files::{read_note_with, write_note, FileError, PathGuard};
use crate::vault::walk::{note_rels, walk, EntryKind, MAX_NOTE_BYTES};
use crate::vault::stamps::Stamps;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder at the vault root where external dropped and pasted images land.
pub const ASSETS_DIR: &str = "assets";

/// What kind of raster image these bytes actually are, checked by file signature rather than extension.
///
/// Refusing anything outside these four formats (notably SVG and HTML) keeps inline preview free of active
/// markup: a `blob:` image created from verified PNG/JPEG/GIF/WebP bytes cannot execute script.
pub fn detect_raster_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(("png", "image/png"));
    }
    if bytes.len() >= 3 && bytes.starts_with(b"\xff\xd8\xff") {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        return Some(("gif", "image/gif"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("webp", "image/webp"));
    }
    None
}

/// Base64 encoder (RFC 4648 standard alphabet) so image bytes travel cleanly over JSON IPC without pulling in
/// another dependency or serialising megabytes as JSON number arrays.
pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Decode standard Base64 (ignoring ASCII whitespace) for dropped/pasted image payloads from the webview.
pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(format!("invalid base64 byte 0x{b:02x}")),
        }
    }
    let clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    if !clean.len().is_multiple_of(4) {
        return Err("base64 length must be a multiple of 4".to_string());
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let pad = chunk.iter().rev().take_while(|&&b| b == b'=').count();
        if pad > 2 || (pad == 1 && chunk[3] != b'=') || (pad == 2 && (chunk[2] != b'=' || chunk[3] != b'=')) {
            return Err("invalid base64 padding".to_string());
        }
        let a = val(chunk[0])? as u32;
        let b = val(chunk[1])? as u32;
        let c = if pad >= 2 { 0 } else { val(chunk[2])? as u32 };
        let d = if pad >= 1 { 0 } else { val(chunk[3])? as u32 };
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((n >> 16) & 0xff) as u8);
        if pad < 2 {
            out.push(((n >> 8) & 0xff) as u8);
        }
        if pad < 1 {
            out.push((n & 0xff) as u8);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedImageDto {
    /// Vault-relative path with `/` separators, e.g. `assets/diagram.png`.
    pub rel: String,
    /// Suggested alt text derived from the stem.
    pub alt: String,
    /// True when an identical image already existed in `assets/` and was reused instead of duplicated.
    pub deduplicated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultImageDto {
    pub rel: String,
    pub mime: String,
    pub base64: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageCatalogEntryDto {
    pub rel: String,
    pub name: String,
    pub size: u64,
    pub mtime_ms: Option<u64>,
    pub alt_texts: Vec<String>,
    pub linked_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagEntryDto {
    pub tag: String,
    pub count: usize,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultIndexExtrasDto {
    pub images: Vec<ImageCatalogEntryDto>,
    pub tags: Vec<TagEntryDto>,
}

fn sanitize_stem(suggested_name: &str) -> String {
    let base = suggested_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(suggested_name)
        .trim();
    let stem = match base.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s,
        _ => base,
    };
    let mut cleaned = String::with_capacity(stem.len());
    let mut last_dash = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            cleaned.push(ch);
            last_dash = ch == '-';
        } else if (ch.is_whitespace() || ch == '.') && !cleaned.is_empty() && !last_dash {
            cleaned.push('-');
            last_dash = true;
        }
    }
    let cleaned = cleaned.trim_matches(['-', '_', '.']).to_string();
    let generic = cleaned.is_empty()
        || cleaned.eq_ignore_ascii_case("image")
        || cleaned.eq_ignore_ascii_case("paste")
        || cleaned.eq_ignore_ascii_case("clipboard")
        || cleaned.eq_ignore_ascii_case("blob")
        || is_windows_reserved(&cleaned);
    if generic {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("image-{secs}")
    } else {
        cleaned.chars().take(64).collect()
    }
}

fn is_windows_reserved(stem: &str) -> bool {
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "con" | "prn" | "aux" | "nul"
            | "com1" | "com2" | "com3" | "com4" | "com5" | "com6" | "com7" | "com8" | "com9"
            | "lpt1" | "lpt2" | "lpt3" | "lpt4" | "lpt5" | "lpt6" | "lpt7" | "lpt8" | "lpt9"
    )
}

/// Save a dropped or pasted raster image into `assets/` at the vault root, deduplicating identical bytes already
/// stored in `assets/`.
pub fn save_image_asset(root: &Path, suggested_name: &str, bytes: &[u8]) -> Result<SavedImageDto, FileError> {
    if bytes.is_empty() {
        return Err(FileError::Io {
            rel: ASSETS_DIR.to_string(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidInput, "image file is empty"),
        });
    }
    if bytes.len() as u64 > MAX_NOTE_BYTES {
        return Err(FileError::TooLarge { rel: suggested_name.to_string(), limit: MAX_NOTE_BYTES });
    }
    let Some((ext, _mime)) = detect_raster_format(bytes) else {
        return Err(FileError::Io {
            rel: suggested_name.to_string(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "only PNG, JPEG, GIF and WebP raster images can be added directly",
            ),
        });
    };

    let guard = PathGuard::new(root);
    let assets_path = guard.resolve(ASSETS_DIR)?;
    let incoming_hash = sha256_hex(bytes);

    if assets_path.is_dir() {
        if let Ok(read_dir) = std::fs::read_dir(&assets_path) {
            let mut existing_names: Vec<String> = read_dir
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
                .filter_map(|e| e.file_name().into_string().ok())
                .collect();
            existing_names.sort();
            for file_name in existing_names {
                let candidate_rel = format!("{ASSETS_DIR}/{file_name}");
                if let Ok(existing_bytes) = read_note_with(&guard, &candidate_rel) {
                    if existing_bytes.len() == bytes.len()
                        && detect_raster_format(&existing_bytes).is_some()
                        && sha256_hex(&existing_bytes) == incoming_hash
                    {
                        let alt = file_name
                            .rsplit_once('.')
                            .map(|(s, _)| s.replace(['-', '_'], " "))
                            .unwrap_or_else(|| "image".to_string());
                        return Ok(SavedImageDto {
                            rel: candidate_rel,
                            alt,
                            deduplicated: true,
                        });
                    }
                }
            }
        }
    }

    let stem = sanitize_stem(suggested_name);
    let alt = stem.replace(['-', '_'], " ");
    let mut candidate_rel = format!("{ASSETS_DIR}/{stem}.{ext}");
    let mut suffix = 2u32;
    while guard
        .resolve(&candidate_rel)
        .map(|p| std::fs::symlink_metadata(p).is_ok())
        .unwrap_or(false)
    {
        candidate_rel = format!("{ASSETS_DIR}/{stem}-{suffix}.{ext}");
        suffix += 1;
    }

    write_note(root, &candidate_rel, bytes)?;
    Ok(SavedImageDto {
        rel: candidate_rel,
        alt,
        deduplicated: false,
    })
}

/// Read a raster image inside the vault behind `PathGuard`, verifying its byte signature before returning it.
pub fn read_vault_image(root: &Path, rel: &str) -> Result<VaultImageDto, FileError> {
    let guard = PathGuard::new(root);
    let bytes = read_note_with(&guard, rel)?;
    let Some((_ext, mime)) = detect_raster_format(&bytes) else {
        return Err(FileError::Io {
            rel: rel.to_string(),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "not a supported raster image (PNG, JPEG, GIF or WebP)",
            ),
        });
    };
    Ok(VaultImageDto {
        rel: rel.to_string(),
        mime: mime.to_string(),
        size: bytes.len() as u64,
        base64: encode_base64(&bytes),
    })
}

/// Resolve a relative link path written inside `from_note` against the vault root (producing `/` separators).
pub fn resolve_relative_in_vault(from_note: &str, raw_target: &str) -> Option<String> {
    let target = raw_target.trim();
    if target.is_empty() || target.starts_with('/') || target.starts_with('\\') || target.contains(':') {
        return None;
    }
    let target = target.split(['#', '?']).next().unwrap_or(target).trim();
    if target.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = match from_note.rfind('/') {
        Some(idx) => from_note[..idx].split('/').filter(|p| !p.is_empty()).collect(),
        None => Vec::new(),
    };
    for seg in target.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Scan vault images, `![alt](...)` captions, and `#tags` (both frontmatter `tags` and inline `#tag` tokens).
pub fn collect_vault_extras(root: &Path) -> VaultIndexExtrasDto {
    let stamps = Stamps::empty(root);
    let entries = walk(root, &stamps).unwrap_or_default();
    let guard = PathGuard::new(root);

    let mut image_map: BTreeMap<String, ImageCatalogEntryDto> = BTreeMap::new();
    let mut lower_to_rel: BTreeMap<String, String> = BTreeMap::new();
    for entry in &entries {
        if entry.kind == EntryKind::Image {
            let name = entry.rel.rsplit('/').next().unwrap_or(&entry.rel).to_string();
            let mtime_ms = entry
                .mtime
                .duration_since(UNIX_EPOCH)
                .ok()
                .map(|d| d.as_millis() as u64)
                .filter(|&ms| ms > 0);
            lower_to_rel.insert(entry.rel.to_ascii_lowercase(), entry.rel.clone());
            image_map.insert(
                entry.rel.clone(),
                ImageCatalogEntryDto {
                    rel: entry.rel.clone(),
                    name,
                    size: entry.size,
                    mtime_ms,
                    alt_texts: Vec::new(),
                    linked_notes: Vec::new(),
                },
            );
        }
    }

    let mut tag_map: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    if let Ok(notes) = note_rels(root) {
        for note in notes {
            let Ok(bytes) = read_note_with(&guard, &note) else { continue };
            let Ok(text) = std::str::from_utf8(&bytes) else { continue };

            for tag in extract_tags(text) {
                tag_map.entry(tag).or_default().insert(note.clone());
            }

            for (alt, target) in extract_markdown_images(text) {
                if let Some(resolved) = resolve_relative_in_vault(&note, &target) {
                    if let Some(canonical) = lower_to_rel.get(&resolved.to_ascii_lowercase()).cloned() {
                        if let Some(record) = image_map.get_mut(&canonical) {
                            if !record.linked_notes.contains(&note) {
                                record.linked_notes.push(note.clone());
                            }
                            let trimmed_alt = alt.trim();
                            if !trimmed_alt.is_empty() && !record.alt_texts.iter().any(|a| a.eq_ignore_ascii_case(trimmed_alt)) {
                                record.alt_texts.push(trimmed_alt.to_string());
                            }
                        }
                    }
                }
            }
        }
    }

    let mut tags: Vec<TagEntryDto> = tag_map
        .into_iter()
        .map(|(tag, notes_set)| {
            let notes: Vec<String> = notes_set.into_iter().collect();
            TagEntryDto { count: notes.len(), tag, notes }
        })
        .collect();
    tags.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));

    VaultIndexExtrasDto {
        images: image_map.into_values().collect(),
        tags,
    }
}

fn extract_markdown_images(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    let body_start = crate::render::frontmatter_end(text);
    for line in text[body_start..].lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut rest = line;
        while let Some(idx) = rest.find("![") {
            let after_bang = &rest[idx + 2..];
            let Some(close_bracket) = after_bang.find("](") else {
                rest = after_bang;
                continue;
            };
            let alt = &after_bang[..close_bracket];
            let after_paren = &after_bang[close_bracket + 2..];
            let Some(close_paren) = after_paren.find(')') else {
                break;
            };
            let raw_dest = after_paren[..close_paren].trim();
            let dest = match raw_dest.strip_prefix('<').and_then(|s| s.strip_suffix('>')) {
                Some(angle) => angle,
                None => raw_dest.split_whitespace().next().unwrap_or(raw_dest),
            };
            if !dest.is_empty() {
                out.push((alt.to_string(), dest.to_string()));
            }
            rest = &after_paren[close_paren + 1..];
        }
    }
    out
}

/// Extract normalized lowercase tags from YAML frontmatter `tags` and inline `#tag` tokens outside code fences.
pub fn extract_tags(text: &str) -> BTreeSet<String> {
    let mut tags = BTreeSet::new();
    let fm_end = crate::render::frontmatter_end(text);
    if fm_end > 0 {
        let fm = &text[..fm_end];
        let mut in_tags_list = false;
        for line in fm.lines() {
            let trimmed = line.trim();
            if trimmed == "---" || trimmed.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("tags:") {
                let rest = rest.trim();
                if rest.is_empty() {
                    in_tags_list = true;
                } else {
                    in_tags_list = false;
                    let inner = rest.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(rest);
                    for part in inner.split(',') {
                        if let Some(clean) = normalize_tag(part) {
                            tags.insert(clean);
                        }
                    }
                }
            } else if in_tags_list {
                if let Some(item) = trimmed.strip_prefix("- ") {
                    if let Some(clean) = normalize_tag(item) {
                        tags.insert(clean);
                    }
                } else if !line.starts_with([' ', '\t']) {
                    in_tags_list = false;
                }
            }
        }
    }

    let mut in_fence = false;
    for line in text[fm_end..].lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0;
        let mut in_inline_code = false;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                in_inline_code = !in_inline_code;
                i += 1;
                continue;
            }
            if !in_inline_code && bytes[i] == b'#' {
                let prev_ok = i == 0 || bytes[i - 1].is_ascii_whitespace() || matches!(bytes[i - 1], b'(' | b'[' | b',');
                if prev_ok {
                    let rest = &line[i + 1..];
                    let token: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || matches!(*c, '-' | '_' | '/'))
                        .collect();
                    // Must contain at least one letter so `#123` issue numbers and `##` headings are not tags.
                    if !token.is_empty() && token.chars().any(|c| c.is_alphabetic()) {
                        if let Some(clean) = normalize_tag(&token) {
                            tags.insert(clean);
                        }
                    }
                    i += 1 + token.len();
                    continue;
                }
            }
            i += 1;
        }
    }
    tags
}

fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches(['"', '\''])
        .trim_start_matches('#')
        .trim_matches('/')
        .to_lowercase();
    if trimmed.is_empty() || !trimmed.chars().any(|c| c.is_alphabetic()) {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINY_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D', b'R',
    ];

    #[test]
    fn base64_round_trips_arbitrary_lengths() {
        for len in [0usize, 1, 2, 3, 4, 5, 16, 31] {
            let data: Vec<u8> = (0..len).map(|i| (i * 37 % 251) as u8).collect();
            let encoded = encode_base64(&data);
            assert_eq!(decode_base64(&encoded).unwrap(), data);
        }
    }

    #[test]
    fn saves_into_assets_deduplicates_identical_bytes_and_refuses_non_raster_files() {
        let dir = tempfile::tempdir().unwrap();
        let first = save_image_asset(dir.path(), "My Diagram!.png", TINY_PNG).unwrap();
        assert_eq!(first.rel, "assets/My-Diagram.png");
        assert!(!first.deduplicated);

        let dup = save_image_asset(dir.path(), "another-name.png", TINY_PNG).unwrap();
        assert_eq!(dup.rel, "assets/My-Diagram.png");
        assert!(dup.deduplicated);

        let mut other = TINY_PNG.to_vec();
        other.push(99);
        let second = save_image_asset(dir.path(), "My Diagram!.png", &other).unwrap();
        assert_eq!(second.rel, "assets/My-Diagram-2.png");

        let svg = save_image_asset(dir.path(), "evil.png", b"<svg onload=alert(1)>");
        assert!(svg.is_err());

        let read_back = read_vault_image(dir.path(), &first.rel).unwrap();
        assert_eq!(read_back.mime, "image/png");
        assert_eq!(decode_base64(&read_back.base64).unwrap(), TINY_PNG);
    }

    #[test]
    fn extracts_frontmatter_and_inline_tags_and_image_captions() {
        let dir = tempfile::tempdir().unwrap();
        save_image_asset(dir.path(), "kestrel.png", TINY_PNG).unwrap();
        write_note(
            dir.path(),
            "field/log.md",
            b"---\ntags: [Birds, field-work]\n---\n# Observation\n\nSaw a #raptor near the gate (#42 ignored).\n\n![Kestrel on gatepost](../assets/kestrel.png)\n\n```\n#not-a-tag\n```\n",
        )
        .unwrap();
        let extras = collect_vault_extras(dir.path());
        let tag_names: Vec<&str> = extras.tags.iter().map(|t| t.tag.as_str()).collect();
        assert_eq!(tag_names, vec!["birds", "field-work", "raptor"]);
        assert_eq!(extras.images.len(), 1);
        assert_eq!(extras.images[0].rel, "assets/kestrel.png");
        assert_eq!(extras.images[0].alt_texts, vec!["Kestrel on gatepost"]);
        assert_eq!(extras.images[0].linked_notes, vec!["field/log.md"]);
    }
}
