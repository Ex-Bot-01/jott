//! Reading documents for import into an OKF bundle: Markdown, text, web pages, Word, PowerPoint, Excel and PDF.
//!
//! Everything happens on this machine; nothing is uploaded. Each document becomes Markdown plus the little metadata
//! the document itself states. The chat model later cites places in the source as "p. 12", "slide 4" or
//! "sheet Budget", so those places are written as headings, and spreadsheet numbers are kept exactly as stored.
//! Office files are zip archives of XML; they are read with size limits, so a crafted file cannot fill the memory.

use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Real Office parts are a few MB; more than this is almost always a zip bomb.
const MAX_PART: u64 = 50 * 1024 * 1024;
const MAX_UNPACKED: u64 = 200 * 1024 * 1024;
const MAX_DOWNLOAD: usize = 25 * 1024 * 1024;
/// A model reads a few thousand rows at most, so more only costs tokens.
const MAX_ROWS: usize = 1000;
const MAX_COLS: usize = 50;

/// One document read for import.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Extracted {
    /// Stable lowercase slug for this source: [a-z0-9-], max 48 chars, from the file stem or URL host+path. Never empty ("source").
    pub source_id: String,
    /// "md" | "txt" | "html" | "docx" | "pptx" | "xlsx" | "pdf"
    pub kind: String,
    /// The absolute file path, or the URL.
    pub origin: String,
    /// The file name ("Report Q3.docx") or the URL's last path segment / host.
    pub file_name: String,
    pub title: Option<String>,
    /// Only from document metadata. Never from the OS, because the person importing is not the author.
    pub author: Option<String>,
    /// Only from document metadata (RFC 3339 or YYYY-MM-DD). Never the file time, which changes on every copy.
    pub modified: Option<String>,
    pub markdown: String,
    /// Lowercase hex SHA-256 of the original bytes.
    pub sha256: String,
    /// Sentences about what could not be read faithfully.
    pub warnings: Vec<String>,
}

/// What a converter found, before the parts every format shares are added.
#[derive(Default)]
struct Doc {
    title: Option<String>,
    author: Option<String>,
    modified: Option<String>,
    markdown: String,
    warnings: Vec<String>,
}

fn kind_for_extension(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "md" | "markdown" => Some("md"),
        "txt" => Some("txt"),
        "html" | "htm" => Some("html"),
        "docx" => Some("docx"),
        "pptx" => Some("pptx"),
        "xlsx" => Some("xlsx"),
        "pdf" => Some("pdf"),
        _ => None,
    }
}

/// Extensions Jott can import: md, markdown, txt, html, htm, docx, pptx, xlsx, pdf (case-insensitive).
pub fn supported(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).and_then(kind_for_extension).is_some()
}

/// Read and convert one file. Errors are one sentence naming the file.
pub fn extract_file(path: &Path) -> Result<Extracted, String> {
    let file_name =
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let kind = path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(kind_for_extension)
        .ok_or_else(|| format!("{file_name} is not a file type Jott can import."))?;
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {file_name}: {e}."))?;
    let origin = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).display().to_string();
    extract_bytes(&bytes, kind, &origin, &file_name)
}

/// Convert bytes already in memory, for example a downloaded page.
pub fn extract_bytes(bytes: &[u8], kind: &str, origin: &str, file_name: &str) -> Result<Extracted, String> {
    let kind = kind_for_extension(kind).ok_or_else(|| format!("Jott cannot import {file_name}: “{kind}” is not a supported type."))?;
    let doc = match kind {
        "md" | "txt" => Ok(text(bytes)),
        "html" => html(bytes),
        "docx" => docx(bytes),
        "pptx" => pptx(bytes),
        "xlsx" => xlsx(bytes),
        _ => pdf(bytes),
    }
    .map_err(|e| format!("Could not read {file_name}: {e}"))?;
    let mut warnings = doc.warnings;
    if doc.markdown.trim().is_empty() && warnings.is_empty() {
        warnings.push("Jott found no text in this document.".to_string());
    }
    Ok(Extracted {
        source_id: source_id(origin, file_name),
        kind: kind.to_string(),
        origin: origin.to_string(),
        file_name: file_name.to_string(),
        title: clean_meta(doc.title),
        author: clean_meta(doc.author),
        modified: doc.modified,
        markdown: doc.markdown,
        sha256: Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect(),
        warnings,
    })
}

fn clean_meta(value: Option<String>) -> Option<String> {
    value.map(|v| v.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|v| !v.is_empty())
}

fn source_id(origin: &str, file_name: &str) -> String {
    if let Ok(url) = reqwest::Url::parse(origin) {
        if matches!(url.scheme(), "http" | "https") {
            let host = url.host_str().unwrap_or("");
            return slug(&format!("{}{}", host.strip_prefix("www.").unwrap_or(host), url.path()));
        }
    }
    let stem = Path::new(file_name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    slug(&stem)
}

/// Slug rule used for `source_id`: lowercase ASCII letters, digits and single dashes, at most 48 characters.
pub fn slug(text: &str) -> String {
    let mut raw = String::new();
    for c in text.chars().flat_map(char::to_lowercase) {
        let mapped = match c {
            'a'..='z' | '0'..='9' => {
                raw.push(c);
                continue;
            }
            'ä' | 'æ' => "ae",
            'ö' | 'œ' => "oe",
            'ü' => "ue",
            'ß' => "ss",
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ą' => "a",
            'ç' | 'ć' | 'č' => "c",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => "e",
            'ì' | 'í' | 'î' | 'ï' => "i",
            'ñ' | 'ń' | 'ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' => "o",
            'ù' | 'ú' | 'û' | 'ů' => "u",
            'ý' | 'ÿ' => "y",
            'ł' => "l",
            'ř' => "r",
            'š' | 'ś' => "s",
            'ž' | 'ź' | 'ż' => "z",
            _ => "-",
        };
        raw.push_str(mapped);
    }
    let mut out = String::new();
    for part in raw.split('-').filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(part);
    }
    out.truncate(48);
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "source".to_string()
    } else {
        out.to_string()
    }
}

/// "html" | "pdf" | "md" | "txt" from an HTTP Content-Type, falling back to the URL's extension.
pub fn kind_for_content_type(content_type: Option<&str>, url: &str) -> Option<&'static str> {
    let from_extension = match url_extension(url).as_deref() {
        Some("html" | "htm" | "xhtml") => Some("html"),
        Some("pdf") => Some("pdf"),
        Some("md" | "markdown") => Some("md"),
        Some("txt") => Some("txt"),
        _ => None,
    };
    let mime = content_type.map(|c| c.split(';').next().unwrap_or("").trim().to_ascii_lowercase());
    match mime.as_deref() {
        Some("text/html" | "application/xhtml+xml") => Some("html"),
        Some("application/pdf" | "application/x-pdf") => Some("pdf"),
        Some("text/markdown" | "text/x-markdown") => Some("md"),
        // Many servers send Markdown files as plain text.
        Some("text/plain") => Some(if from_extension == Some("md") { "md" } else { "txt" }),
        _ => from_extension,
    }
}

fn url_extension(url: &str) -> Option<String> {
    let path = match reqwest::Url::parse(url) {
        Ok(u) => u.path().to_string(),
        Err(_) => url.split(['?', '#']).next().unwrap_or("").to_string(),
    };
    let last = path.rsplit('/').next()?;
    let (_, ext) = last.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

/// Download one http(s) URL and convert it. The body is capped at 25 MB.
pub async fn fetch_url(client: &reqwest::Client, url: &str) -> Result<Extracted, String> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|_| format!("{url} is not a valid web address."))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("{url} is not an http or https address, so Jott does not download it."));
    }
    let mut response =
        client.get(parsed.clone()).send().await.map_err(|e| format!("Could not download {url}: {e}."))?;
    if !response.status().is_success() {
        return Err(format!("Could not download {url}: the server answered {}.", response.status()));
    }
    if response.content_length().is_some_and(|n| n > MAX_DOWNLOAD as u64) {
        return Err(format!("{url} is larger than 25 MB, more than Jott imports."));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let kind = kind_for_content_type(content_type.as_deref(), response.url().as_str())
        .ok_or_else(|| format!("{url} is not a web page, PDF, Markdown or text file, so Jott cannot import it."))?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| format!("Could not download {url}: {e}."))? {
        if body.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(format!("{url} is larger than 25 MB, more than Jott imports."));
        }
        body.extend_from_slice(&chunk);
    }
    let file_name = url_file_name(&parsed);
    let origin = url.trim().to_string();
    // PDF and HTML conversion is CPU work that must not stall the async runtime.
    tokio::task::spawn_blocking(move || extract_bytes(&body, kind, &origin, &file_name))
        .await
        .map_err(|_| format!("Could not read {url}: the conversion stopped unexpectedly."))?
}

fn url_file_name(url: &reqwest::Url) -> String {
    let last = url.path_segments().and_then(|mut s| s.rfind(|p| !p.is_empty()).map(percent_decode));
    last.unwrap_or_else(|| url.host_str().unwrap_or("page").to_string())
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------------------------------------------
// Text, Markdown and HTML

/// Decodes text that is not always UTF-8. Old Windows files are usually Windows-1252, which keeps umlauts that a
/// lossy UTF-8 decode would turn into replacement characters.
fn decode(bytes: &[u8], declared: Option<&str>) -> (String, Option<String>) {
    if let Some((encoding, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        let (text, _) = encoding.decode_without_bom_handling(&bytes[bom..]);
        return (text.into_owned(), None);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_string(), None);
    }
    if let Some(encoding) = declared.and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes())) {
        let (text, _, _) = encoding.decode(bytes);
        return (text.into_owned(), None);
    }
    let (text, _, _) = encoding_rs::WINDOWS_1252.decode(bytes);
    let warning = "This file is not UTF-8; Jott read it as Windows-1252 (Western European), so some characters may be wrong.";
    (text.into_owned(), Some(warning.to_string()))
}

fn text(bytes: &[u8]) -> Doc {
    let (text, warning) = decode(bytes, None);
    let markdown = text.replace("\r\n", "\n");
    Doc { title: markdown_title(&markdown), markdown, warnings: warning.into_iter().collect(), ..Doc::default() }
}

fn markdown_title(text: &str) -> Option<String> {
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---").or(rest.starts_with("---").then_some(0)) {
            for line in rest[..end].lines() {
                if let Some(value) = line.strip_prefix("title:") {
                    let value = value.trim().trim_matches(|c| c == '"' || c == '\'').trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                }
            }
        }
    }
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if !in_fence {
            if let Some(heading) = line.strip_prefix("# ") {
                let heading = heading.trim().trim_end_matches('#').trim();
                if !heading.is_empty() {
                    return Some(heading.to_string());
                }
            }
        }
    }
    None
}

fn html(bytes: &[u8]) -> Result<Doc, String> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    let declared = head.find("charset=").map(|i| {
        head[i + 8..].trim_start_matches(['"', '\'']).split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).next().unwrap_or("").to_string()
    });
    let (source, warning) = decode(bytes, declared.as_deref());
    let lower = source.to_ascii_lowercase();
    let metas = html_metas(&source, &lower);
    let options = htmd::options::Options {
        bullet_list_marker: htmd::options::BulletListMarker::Dash,
        ul_bullet_spacing: 1,
        ol_number_spacing: 1,
        pad_table_cells: false,
        ..Default::default()
    };
    let converter = htmd::HtmlToMarkdown::builder()
        .options(options)
        .skip_tags(vec![
            "head", "script", "style", "noscript", "nav", "header", "footer", "aside", "form", "svg", "template",
            "iframe", "img", "picture", "video", "audio", "canvas", "button",
        ])
        .build();
    let converted = catch_unwind(AssertUnwindSafe(|| converter.convert(source.as_str())))
        .map_err(|_| "the HTML converter failed on this page.".to_string())?
        .map_err(|e| format!("the page could not be converted ({e})."))?;
    let markdown = collapse_blank_lines(&converted);
    let title = html_title(&source, &lower)
        .or_else(|| meta(&metas, &["og:title", "twitter:title"]))
        .or_else(|| markdown_title(&markdown));
    let author = meta(&metas, &["author", "article:author", "dc.creator", "dcterms.creator"])
        .filter(|a| !a.starts_with("http"));
    let modified = meta(&metas, &["article:modified_time", "og:updated_time", "dcterms.modified", "last-modified"])
        .and_then(|d| normalize_date(&d));
    Ok(Doc { title, author, modified, markdown, warnings: warning.into_iter().collect() })
}

/// At most one blank line in a row; converters leave many where removed elements were.
fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::new();
    let mut blank = 0;
    for line in text.trim().lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
            out.push('\n');
        } else {
            blank = 0;
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn html_title(source: &str, lower: &str) -> Option<String> {
    let start = lower.find("<title")?;
    let open_end = start + lower[start..].find('>')? + 1;
    let close = open_end + lower[open_end..].find("</title")?;
    Some(decode_entities(&source[open_end..close])).filter(|t| !t.trim().is_empty())
}

fn html_metas(source: &str, lower: &str) -> Vec<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = lower[pos..].find("<meta") {
        let start = pos + i + 5;
        let Some(len) = lower[start..].find('>') else { break };
        out.push(parse_attributes(&source[start..start + len]));
        pos = start + len;
    }
    out
}

fn parse_attributes(s: &str) -> Vec<(String, String)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'/' {
            i += 1;
        }
        let name = s[name_start..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let quote = b[i];
                let start = i + 1;
                i = start;
                while i < b.len() && b[i] != quote {
                    i += 1;
                }
                value = decode_entities(&s[start..i]);
                i += 1;
            } else {
                let start = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                value = decode_entities(&s[start..i]);
            }
        }
        if !name.is_empty() {
            out.push((name, value));
        } else if i == name_start {
            i += 1;
        }
    }
    out
}

fn meta(metas: &[Vec<(String, String)>], keys: &[&str]) -> Option<String> {
    for key in keys {
        for attrs in metas {
            let get = |k: &str| attrs.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
            let named = get("name").or(get("property")).or(get("http-equiv")).map(str::to_ascii_lowercase);
            if named.as_deref() == Some(*key) {
                if let Some(content) = get("content").map(str::trim).filter(|c| !c.is_empty()) {
                    return Some(content.to_string());
                }
            }
        }
    }
    None
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e <= 10);
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, e))
        });
        match decoded {
            Some((c, e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Keeps a date only if it is already RFC 3339 or starts with YYYY-MM-DD; anything else would be a guess.
fn normalize_date(value: &str) -> Option<String> {
    let v = value.trim();
    let b = v.as_bytes();
    let is_date = b.len() >= 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit);
    if !is_date {
        return None;
    }
    let full = b.len() >= 20
        && (b[10] == b'T' || b[10] == b't')
        && b[13] == b':'
        && b[16] == b':'
        && (v.ends_with(['Z', 'z']) || v[19..].contains(['+', '-']));
    Some(if full { v.to_string() } else { v[..10].to_string() })
}

// ---------------------------------------------------------------------------------------------------------------
// XML and Office packages

/// A small element tree. Office parts are read whole, and walking a tree is much simpler than a streaming state
/// machine for Word and PowerPoint. Spreadsheets, which can be large, are streamed instead.
#[derive(Debug, Default)]
struct El {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Node>,
}

#[derive(Debug)]
enum Node {
    El(El),
    Text(String),
}

impl El {
    /// The attribute `key` ("w:val", "Id"). Office files may use other prefixes for the same namespace, so a
    /// prefixed key also matches another prefix with the same local name.
    fn attr(&self, key: &str) -> Option<&str> {
        if let Some((_, v)) = self.attrs.iter().find(|(k, _)| k == key) {
            return Some(v);
        }
        let (_, local) = key.split_once(':')?;
        self.attrs.iter().find(|(k, _)| k.split_once(':').is_some_and(|(_, l)| l == local)).map(|(_, v)| v.as_str())
    }

    fn elements(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|k| match k {
            Node::El(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    fn child(&self, name: &str) -> Option<&El> {
        self.elements().find(|e| e.name == name)
    }

    fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> {
        self.elements().filter(move |e| e.name == name)
    }

    fn path(&self, names: &[&str]) -> Option<&El> {
        names.iter().try_fold(self, |el, name| el.child(name))
    }

    fn find(&self, name: &str) -> Option<&El> {
        self.elements().find_map(|e| if e.name == name { Some(e) } else { e.find(name) })
    }

    /// All text inside, skipping elements named in `skip` (for example phonetic guides in spreadsheets).
    fn text_except(&self, skip: &[&str]) -> String {
        let mut out = String::new();
        self.collect_text(skip, &mut out);
        out
    }

    fn collect_text(&self, skip: &[&str], out: &mut String) {
        for kid in &self.kids {
            match kid {
                Node::Text(t) => out.push_str(t),
                Node::El(e) if !skip.contains(&e.name.as_str()) => e.collect_text(skip, out),
                Node::El(_) => {}
            }
        }
    }

    fn text(&self) -> String {
        self.text_except(&[])
    }
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn element(start: &BytesStart) -> El {
    let name = local(start.name().as_ref()).to_string();
    let attrs = start
        .attributes()
        .flatten()
        .map(|a| (a.key.as_ref().to_string(), decode_entities(&a.value)))
        .collect();
    El { name, attrs, kids: Vec::new() }
}

fn resolve_ref(r: &BytesRef) -> String {
    if let Ok(Some(c)) = r.resolve_char_ref() {
        return c.to_string();
    }
    match &**r {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        _ => "",
    }
    .to_string()
}

fn push_text(stack: &mut [El], text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(top) = stack.last_mut() {
        if let Some(Node::Text(t)) = top.kids.last_mut() {
            t.push_str(text);
        } else {
            top.kids.push(Node::Text(text.to_string()));
        }
    }
}

fn close(stack: &mut Vec<El>) {
    if stack.len() > 1 {
        if let Some(el) = stack.pop() {
            if let Some(parent) = stack.last_mut() {
                parent.kids.push(Node::El(el));
            }
        }
    }
}

/// Parses XML into a tree under an unnamed root; the document element is its child.
fn parse_xml(xml: &str, part: &str) -> Result<El, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut stack = vec![El::default()];
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => stack.push(element(&e)),
            Ok(Event::Empty(e)) => {
                let el = element(&e);
                if let Some(top) = stack.last_mut() {
                    top.kids.push(Node::El(el));
                }
            }
            Ok(Event::End(_)) => close(&mut stack),
            Ok(Event::Text(t)) => push_text(&mut stack, &t.xml10_content()),
            Ok(Event::CData(t)) => push_text(&mut stack, &t.into_inner()),
            Ok(Event::GeneralRef(r)) => push_text(&mut stack, &resolve_ref(&r)),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("its part {part} is not valid XML ({e}).")),
        }
    }
    while stack.len() > 1 {
        close(&mut stack);
    }
    Ok(stack.pop().unwrap_or_default())
}

struct Rel {
    target: String,
    kind: String,
    external: bool,
}

/// An Office file: a zip archive whose parts are read with a per-part and a total size limit.
struct Package<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    budget: u64,
}

impl<'a> Package<'a> {
    fn open(bytes: &'a [u8], what: &str) -> Result<Self, String> {
        let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| {
            format!("it is not a valid {what} file (password-protected files cannot be read; remove the password first).")
        })?;
        Ok(Package { zip, budget: MAX_UNPACKED })
    }

    fn read(&mut self, name: &str) -> Result<Option<String>, String> {
        let mut file = match self.zip.by_name(name) {
            Ok(f) => f,
            Err(zip::result::ZipError::FileNotFound) => return Ok(None),
            Err(e) => return Err(format!("its part {name} cannot be unpacked ({e}).")),
        };
        let limit = MAX_PART.min(self.budget);
        let mut buf = Vec::new();
        (&mut file)
            .take(limit + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("its part {name} cannot be unpacked ({e})."))?;
        if buf.len() as u64 > limit {
            return Err("it unpacks to more than Jott reads (50 MB per part, 200 MB in total); it may be damaged or a zip bomb.".to_string());
        }
        self.budget -= buf.len() as u64;
        let text = buf.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&buf);
        Ok(Some(String::from_utf8_lossy(text).into_owned()))
    }

    fn xml(&mut self, name: &str) -> Result<Option<El>, String> {
        match self.read(name)? {
            Some(text) => parse_xml(&text, name).map(Some),
            None => Ok(None),
        }
    }

    /// The relationships of `part`, keyed by id, with targets resolved to part names.
    fn rels(&mut self, part: &str) -> Result<HashMap<String, Rel>, String> {
        let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
        let rels_name = if dir.is_empty() { format!("_rels/{file}.rels") } else { format!("{dir}/_rels/{file}.rels") };
        let mut out = HashMap::new();
        let Some(root) = self.xml(&rels_name)? else { return Ok(out) };
        let Some(list) = root.child("Relationships") else { return Ok(out) };
        for rel in list.children("Relationship") {
            let (Some(id), Some(target)) = (rel.attr("Id"), rel.attr("Target")) else { continue };
            let external = rel.attr("TargetMode").is_some_and(|m| m.eq_ignore_ascii_case("external"));
            let target = if external { target.to_string() } else { resolve_target(dir, target) };
            out.insert(id.to_string(), Rel { target, kind: rel.attr("Type").unwrap_or("").to_string(), external });
        }
        Ok(out)
    }

    /// Title, creator and modified date from `docProps/core.xml`.
    fn core(&mut self, doc: &mut Doc) -> Result<(), String> {
        let Some(root) = self.xml("docProps/core.xml")? else { return Ok(()) };
        let Some(props) = root.elements().next() else { return Ok(()) };
        let get = |name: &str| props.child(name).map(El::text).filter(|t| !t.trim().is_empty());
        doc.title = get("title");
        doc.author = get("creator");
        doc.modified = get("modified").and_then(|d| normalize_date(&d));
        Ok(())
    }
}

fn resolve_target(dir: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Markdown blocks; list items follow each other directly, everything else is separated by a blank line.
#[derive(Default)]
struct Blocks(Vec<(String, bool)>);

impl Blocks {
    fn push(&mut self, text: String, list: bool) {
        if !text.trim().is_empty() {
            self.0.push((text, list));
        }
    }

    fn join(&self) -> String {
        let mut out = String::new();
        let mut previous_list = false;
        for (i, (text, list)) in self.0.iter().enumerate() {
            if i > 0 {
                out.push_str(if *list && previous_list { "\n" } else { "\n\n" });
            }
            out.push_str(text);
            previous_list = *list;
        }
        out
    }
}

fn table_cell(text: &str) -> String {
    text.trim().replace('|', "\\|").replace("\r\n", "\n").replace('\n', "<br>")
}

/// A GFM table; the first row is the header, as GFM requires one.
fn gfm_table(rows: &[Vec<String>]) -> String {
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 || rows.iter().all(|r| r.iter().all(|c| c.trim().is_empty())) {
        return String::new();
    }
    let line = |row: &[String]| {
        let cells: Vec<String> = (0..width).map(|i| table_cell(row.get(i).map(String::as_str).unwrap_or(""))).collect();
        format!("| {} |", cells.join(" | "))
    };
    let mut out = vec![line(&rows[0]), format!("|{}", " --- |".repeat(width))];
    out.extend(rows[1..].iter().map(|r| line(r)));
    out.join("\n")
}

fn finish(markdown: String) -> String {
    let trimmed = markdown.trim();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Word

struct Word {
    rels: HashMap<String, Rel>,
    /// Heading level by style id, from the style's id, its English name or its outline level.
    headings: HashMap<String, usize>,
}

fn heading_level(style: &str) -> Option<usize> {
    let s: String = style.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if s == "title" {
        return Some(1);
    }
    let n: usize = s.strip_prefix("heading")?.parse().ok()?;
    (1..=9).contains(&n).then_some(n.min(6))
}

fn docx(bytes: &[u8]) -> Result<Doc, String> {
    let mut pkg = Package::open(bytes, "Word")?;
    let root = pkg.xml("word/document.xml")?.ok_or("it has no word/document.xml, so it is not a Word document.")?;
    let rels = pkg.rels("word/document.xml")?;
    let mut headings = HashMap::new();
    if let Some(styles) = pkg.xml("word/styles.xml")? {
        for style in styles.child("styles").into_iter().flat_map(|s| s.children("style")) {
            let Some(id) = style.attr("w:styleId") else { continue };
            let level = heading_level(id)
                .or_else(|| style.child("name").and_then(|n| n.attr("w:val")).and_then(heading_level))
                .or_else(|| outline_level(style.child("pPr")));
            if let Some(level) = level {
                headings.insert(id.to_string(), level);
            }
        }
    }
    let mut doc = Doc::default();
    pkg.core(&mut doc)?;
    let word = Word { rels, headings };
    let mut blocks = Blocks::default();
    if let Some(body) = root.path(&["document", "body"]) {
        word_blocks(body, &word, &mut blocks);
    }
    doc.markdown = finish(blocks.join());
    Ok(doc)
}

fn outline_level(ppr: Option<&El>) -> Option<usize> {
    let level: usize = ppr?.child("outlineLvl")?.attr("w:val")?.parse().ok()?;
    (level < 6).then_some(level + 1)
}

fn word_blocks(container: &El, word: &Word, blocks: &mut Blocks) {
    for el in container.elements() {
        match el.name.as_str() {
            "p" => {
                if let Some((text, list)) = word_paragraph(el, word) {
                    blocks.push(text, list);
                }
            }
            "tbl" => blocks.push(word_table(el, word), false),
            "sdt" => {
                if let Some(content) = el.child("sdtContent") {
                    word_blocks(content, word, blocks);
                }
            }
            "customXml" | "ins" | "smartTag" => word_blocks(el, word, blocks),
            _ => {}
        }
    }
}

fn word_paragraph(p: &El, word: &Word) -> Option<(String, bool)> {
    let ppr = p.child("pPr");
    let style = ppr.and_then(|pr| pr.child("pStyle")).and_then(|s| s.attr("w:val"));
    let level = style
        .and_then(|s| word.headings.get(s).copied().or_else(|| heading_level(s)))
        .or_else(|| outline_level(ppr));
    let mut segments = Vec::new();
    word_inline(p, word, &mut segments);
    let text = render_segments(&segments, level.is_some());
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(level) = level {
        return Some((format!("{} {}", "#".repeat(level), text.replace('\n', " ")), false));
    }
    if let Some(num) = ppr.and_then(|pr| pr.child("numPr")) {
        let depth: usize = num.child("ilvl").and_then(|l| l.attr("w:val")).and_then(|v| v.parse().ok()).unwrap_or(0);
        return Some((format!("{}- {}", "  ".repeat(depth.min(8)), text.replace('\n', " ")), true));
    }
    Some((text.to_string(), false))
}

/// A run of text with its emphasis: (text, bold, italic).
type Segment = (String, bool, bool);

fn word_inline(el: &El, word: &Word, out: &mut Vec<Segment>) {
    for kid in el.elements() {
        match kid.name.as_str() {
            "r" => word_run(kid, out),
            "hyperlink" => {
                let mut inner = Vec::new();
                word_inline(kid, word, &mut inner);
                let text = render_segments(&inner, false);
                let url = kid.attr("r:id").and_then(|id| word.rels.get(id)).filter(|r| r.external);
                match url {
                    Some(rel) if !text.trim().is_empty() => {
                        out.push((format!("[{}]({})", text.trim(), rel.target.replace(' ', "%20")), false, false))
                    }
                    _ => out.push((text, false, false)),
                }
            }
            "ins" | "smartTag" | "fldSimple" | "sdt" | "sdtContent" | "customXml" | "bdo" | "dir" => {
                word_inline(kid, word, out)
            }
            _ => {}
        }
    }
}

fn word_run(run: &El, out: &mut Vec<Segment>) {
    let rpr = run.child("rPr");
    let on = |name: &str| {
        rpr.and_then(|r| r.child(name)).is_some_and(|e| !matches!(e.attr("w:val"), Some("0" | "false" | "off")))
    };
    let (bold, italic) = (on("b"), on("i"));
    let mut text = String::new();
    for kid in run.elements() {
        match kid.name.as_str() {
            "t" => text.push_str(&kid.text()),
            "tab" | "ptab" => text.push(' '),
            "br" | "cr" => text.push('\n'),
            "noBreakHyphen" => text.push('-'),
            _ => {}
        }
    }
    if !text.is_empty() {
        out.push((text, bold, italic));
    }
}

fn render_segments(segments: &[Segment], plain: bool) -> String {
    let mut merged: Vec<Segment> = Vec::new();
    for (text, bold, italic) in segments {
        let (bold, italic) = if plain { (false, false) } else { (*bold, *italic) };
        match merged.last_mut() {
            Some(last) if last.1 == bold && last.2 == italic => last.0.push_str(text),
            _ => merged.push((text.clone(), bold, italic)),
        }
    }
    let mut out = String::new();
    for (text, bold, italic) in merged {
        let marker = match (bold, italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            (false, false) => "",
        };
        let inner = text.trim();
        if marker.is_empty() || inner.is_empty() || inner.contains('\n') {
            out.push_str(&text);
        } else {
            let lead = &text[..text.len() - text.trim_start().len()];
            let trail = &text[text.trim_end().len()..];
            out.push_str(&format!("{lead}{marker}{inner}{marker}{trail}"));
        }
    }
    out
}

fn word_table(tbl: &El, word: &Word) -> String {
    let mut rows = Vec::new();
    for tr in tbl.children("tr") {
        let mut row = Vec::new();
        for tc in tr.children("tc") {
            let mut blocks = Blocks::default();
            word_blocks(tc, word, &mut blocks);
            let text = blocks.0.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>().join("\n");
            row.push(text);
            let span: usize =
                tc.path(&["tcPr", "gridSpan"]).and_then(|g| g.attr("w:val")).and_then(|v| v.parse().ok()).unwrap_or(1);
            row.extend(std::iter::repeat_n(String::new(), span.clamp(1, 64) - 1));
        }
        rows.push(row);
    }
    gfm_table(&rows)
}

// ---------------------------------------------------------------------------------------------------------------
// PowerPoint

fn pptx(bytes: &[u8]) -> Result<Doc, String> {
    let mut pkg = Package::open(bytes, "PowerPoint")?;
    let slides = slide_parts(&mut pkg)?;
    let mut doc = Doc::default();
    pkg.core(&mut doc)?;
    if slides.is_empty() {
        doc.warnings.push("This presentation has no slides.".to_string());
        return Ok(doc);
    }
    let mut sections = Vec::new();
    for (i, part) in slides.iter().enumerate() {
        let number = i + 1;
        let Some(slide) = pkg.xml(part)? else { continue };
        let mut title = None;
        let mut blocks = Blocks::default();
        if let Some(tree) = slide.path(&["sld", "cSld", "spTree"]) {
            slide_shapes(tree, &mut title, &mut blocks, false);
        }
        let mut section = match title {
            Some(t) => format!("## Slide {number}: {t}"),
            None => format!("## Slide {number}"),
        };
        let body = blocks.join();
        if !body.is_empty() {
            section.push_str("\n\n");
            section.push_str(&body);
        }
        let rels = pkg.rels(part)?;
        let notes_part = rels.values().find(|r| r.kind.ends_with("/notesSlide") && !r.external).map(|r| r.target.clone());
        if let Some(notes) = notes_part.map(|p| pkg.xml(&p)).transpose()?.flatten() {
            let mut lines = Blocks::default();
            if let Some(tree) = notes.path(&["notes", "cSld", "spTree"]) {
                slide_shapes(tree, &mut None, &mut lines, true);
            }
            let lines: Vec<&str> = lines.0.iter().flat_map(|(t, _)| t.lines()).filter(|l| !l.trim().is_empty()).collect();
            if !lines.is_empty() {
                section.push_str("\n\n> Notes: ");
                section.push_str(&lines.join("\n> "));
            }
        }
        sections.push(section);
    }
    doc.markdown = finish(sections.join("\n\n"));
    Ok(doc)
}

/// Slide parts in presentation order, which is what PowerPoint numbers. Without `presentation.xml`, by file number.
fn slide_parts(pkg: &mut Package) -> Result<Vec<String>, String> {
    let mut parts = Vec::new();
    if let Some(presentation) = pkg.xml("ppt/presentation.xml")? {
        let rels = pkg.rels("ppt/presentation.xml")?;
        if let Some(list) = presentation.path(&["presentation", "sldIdLst"]) {
            for id in list.children("sldId") {
                if let Some(rel) = id.attr("r:id").and_then(|r| rels.get(r)) {
                    parts.push(rel.target.clone());
                }
            }
        }
    }
    if parts.is_empty() {
        let mut numbered: Vec<(u32, String)> = pkg
            .zip
            .file_names()
            .filter_map(|name| {
                let name = name.ok()?;
                let n = name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?.parse().ok()?;
                Some((n, name.to_string()))
            })
            .collect();
        numbered.sort();
        parts = numbered.into_iter().map(|(_, name)| name).collect();
    }
    Ok(parts)
}

fn slide_shapes(tree: &El, title: &mut Option<String>, blocks: &mut Blocks, notes: bool) {
    for shape in tree.elements() {
        match shape.name.as_str() {
            "sp" => {
                let placeholder = shape.path(&["nvSpPr", "nvPr", "ph"]).map(|ph| ph.attr("type").unwrap_or("body"));
                let Some(body) = shape.child("txBody") else { continue };
                match placeholder {
                    Some("title" | "ctrTitle") if !notes && title.is_none() => {
                        let text: Vec<String> = body.children("p").map(slide_paragraph).filter(|t| !t.is_empty()).collect();
                        if !text.is_empty() {
                            *title = Some(text.join(" ").replace('\n', " "));
                        }
                        continue;
                    }
                    Some("sldNum" | "dt" | "ftr" | "hdr" | "sldImg") => continue,
                    _ => {}
                }
                for p in body.children("p") {
                    let text = slide_paragraph(p);
                    if text.is_empty() {
                        continue;
                    }
                    if notes {
                        blocks.push(text, false);
                    } else {
                        let level: usize =
                            p.child("pPr").and_then(|pr| pr.attr("lvl")).and_then(|l| l.parse().ok()).unwrap_or(0);
                        blocks.push(format!("{}- {}", "  ".repeat(level.min(8)), text.replace('\n', " ")), true);
                    }
                }
            }
            "grpSp" => slide_shapes(shape, title, blocks, notes),
            "AlternateContent" => {
                if let Some(choice) = shape.child("Choice").or_else(|| shape.child("Fallback")) {
                    slide_shapes(choice, title, blocks, notes);
                }
            }
            "graphicFrame" => {
                if let Some(tbl) = shape.find("tbl") {
                    let rows: Vec<Vec<String>> = tbl
                        .children("tr")
                        .map(|tr| {
                            tr.children("tc")
                                .map(|tc| {
                                    let merged = tc.attr("hMerge").is_some() || tc.attr("vMerge").is_some();
                                    let paragraphs = tc.child("txBody").into_iter().flat_map(|b| b.children("p"));
                                    let text: Vec<String> = paragraphs.map(slide_paragraph).collect();
                                    if merged { String::new() } else { text.join("\n") }
                                })
                                .collect()
                        })
                        .collect();
                    blocks.push(gfm_table(&rows), false);
                }
            }
            _ => {}
        }
    }
}

fn slide_paragraph(p: &El) -> String {
    let mut text = String::new();
    for kid in p.elements() {
        match kid.name.as_str() {
            "r" | "fld" => {
                if let Some(t) = kid.child("t") {
                    text.push_str(&t.text());
                }
            }
            "br" => text.push('\n'),
            _ => {}
        }
    }
    text.replace('\u{b}', "\n").trim().to_string()
}

// ---------------------------------------------------------------------------------------------------------------
// Excel

fn xlsx(bytes: &[u8]) -> Result<Doc, String> {
    let mut pkg = Package::open(bytes, "Excel")?;
    let workbook = pkg.xml("xl/workbook.xml")?.ok_or("it has no xl/workbook.xml, so it is not an Excel workbook.")?;
    let rels = pkg.rels("xl/workbook.xml")?;
    let shared: Vec<String> = match pkg.xml("xl/sharedStrings.xml")? {
        Some(root) => root
            .child("sst")
            .into_iter()
            .flat_map(|s| s.children("si"))
            .map(|si| si.text_except(&["rPh", "phoneticPr"]))
            .collect(),
        None => Vec::new(),
    };
    let mut doc = Doc::default();
    pkg.core(&mut doc)?;
    let mut sections = Vec::new();
    let sheets = workbook.path(&["workbook", "sheets"]).into_iter().flat_map(|s| s.children("sheet"));
    for sheet in sheets {
        let name = sheet.attr("name").unwrap_or("Sheet").to_string();
        let Some(rel) = sheet.attr("r:id").and_then(|id| rels.get(id)) else { continue };
        let Some(xml) = pkg.read(&rel.target)? else { continue };
        let data = sheet_cells(&xml, &shared, &rel.target)?;
        let (table, cut_cols) = sheet_table(&data.rows);
        if table.is_empty() {
            continue;
        }
        if data.more_rows > 0 || cut_cols > 0 {
            let mut left_out = Vec::new();
            if data.more_rows > 0 {
                left_out.push(format!("{} more rows", data.more_rows));
            }
            if cut_cols > 0 {
                left_out.push(format!("{cut_cols} more columns"));
            }
            doc.warnings.push(format!(
                "Sheet “{name}” is larger than Jott imports: only the first {MAX_ROWS} rows and {MAX_COLS} columns are included; {} were left out.",
                left_out.join(" and ")
            ));
        }
        sections.push(format!("## Sheet {name}\n\n{table}"));
    }
    doc.markdown = finish(sections.join("\n\n"));
    Ok(doc)
}

struct SheetData {
    /// Non-empty rows in order, each a map from column number (1 = A) to the value as written.
    rows: Vec<BTreeMap<u32, String>>,
    more_rows: usize,
}

fn column_number(reference: &str) -> Option<u32> {
    let letters = reference.chars().take_while(char::is_ascii_alphabetic);
    let mut n: u32 = 0;
    let mut any = false;
    for c in letters {
        n = n.checked_mul(26)?.checked_add(c.to_ascii_uppercase() as u32 - 'A' as u32 + 1)?;
        any = true;
    }
    any.then_some(n)
}

/// Streams one worksheet: sheets can be far larger than the part of them Jott keeps.
fn sheet_cells(xml: &str, shared: &[String], part: &str) -> Result<SheetData, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_end_names = false;
    let mut data = SheetData { rows: Vec::new(), more_rows: 0 };
    let mut row: BTreeMap<u32, String> = BTreeMap::new();
    let mut last_col = 0u32;
    let mut cell_col = 0u32;
    let mut cell_type = String::new();
    let mut value = String::new();
    let mut inline = String::new();
    // Where text goes: 1 = <v>, 2 = <is><t>; phonetic runs (<rPh>) are skipped.
    let mut target = 0u8;
    let mut in_phonetic = false;
    let finish_row = |row: &mut BTreeMap<u32, String>, data: &mut SheetData| {
        if !row.is_empty() {
            if data.rows.len() < MAX_ROWS {
                data.rows.push(std::mem::take(row));
            } else {
                data.more_rows += 1;
                row.clear();
            }
        }
    };
    loop {
        let event = reader.read_event().map_err(|e| format!("its part {part} is not valid XML ({e})."))?;
        match event {
            Event::Start(e) | Event::Empty(e) if local(e.name().as_ref()) == "row" => {
                finish_row(&mut row, &mut data);
                last_col = 0;
            }
            Event::Start(e) => match local(e.name().as_ref()) {
                "c" => {
                    let el = element(&e);
                    cell_col = el.attr("r").and_then(column_number).unwrap_or(last_col + 1);
                    last_col = cell_col;
                    cell_type = el.attr("t").unwrap_or("n").to_string();
                    value.clear();
                    inline.clear();
                }
                "v" => target = 1,
                "t" if !in_phonetic => target = 2,
                "rPh" => in_phonetic = true,
                _ => {}
            },
            Event::Empty(e) if local(e.name().as_ref()) == "c" => {
                let el = element(&e);
                last_col = el.attr("r").and_then(column_number).unwrap_or(last_col + 1);
            }
            Event::Text(t) => match target {
                1 => value.push_str(&t.xml10_content()),
                2 => inline.push_str(&t.xml10_content()),
                _ => {}
            },
            Event::GeneralRef(r) => match target {
                1 => value.push_str(&resolve_ref(&r)),
                2 => inline.push_str(&resolve_ref(&r)),
                _ => {}
            },
            Event::End(e) => match local(e.name().as_ref()) {
                "v" | "t" => target = 0,
                "rPh" => in_phonetic = false,
                "c" => {
                    let text = match cell_type.as_str() {
                        "s" => value.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(),
                        "inlineStr" => inline.clone(),
                        "b" => match value.trim() {
                            "1" => "TRUE".to_string(),
                            "0" => "FALSE".to_string(),
                            other => other.to_string(),
                        },
                        _ => value.clone(),
                    };
                    if !text.trim().is_empty() {
                        row.insert(cell_col, text);
                    }
                }
                "row" => finish_row(&mut row, &mut data),
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    finish_row(&mut row, &mut data);
    Ok(data)
}

/// The used range as a GFM table, cut to `MAX_COLS` columns; also returns how many columns were cut.
fn sheet_table(rows: &[BTreeMap<u32, String>]) -> (String, u32) {
    let first = rows.iter().filter_map(|r| r.keys().next()).min().copied();
    let last = rows.iter().filter_map(|r| r.keys().next_back()).max().copied();
    let (Some(first), Some(last)) = (first, last) else { return (String::new(), 0) };
    let width = last - first + 1;
    let kept = width.min(MAX_COLS as u32);
    let table: Vec<Vec<String>> = rows
        .iter()
        .map(|r| (first..first + kept).map(|c| r.get(&c).cloned().unwrap_or_default()).collect())
        .collect();
    (gfm_table(&table), width - kept)
}

// ---------------------------------------------------------------------------------------------------------------
// PDF

fn pdf(bytes: &[u8]) -> Result<Doc, String> {
    // PDF readers sometimes panic on unusual files; one bad file must not take Jott down.
    catch_unwind(|| pdf_pages(bytes))
        .unwrap_or_else(|_| Err("the PDF reader failed on this file; it may be damaged or use features Jott cannot read.".to_string()))
}

fn pdf_pages(bytes: &[u8]) -> Result<Doc, String> {
    use pdf_extract::{Document, Object, PlainTextOutput};
    let mut document = Document::load_mem(bytes).map_err(|e| format!("it is not a readable PDF ({e})."))?;
    if document.is_encrypted() && document.decrypt("").is_err() {
        return Err("it is protected with a password; remove the password and import it again.".to_string());
    }
    let mut doc = Doc::default();
    let info = match document.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => document.get_dictionary(*id).ok(),
        Ok(Object::Dictionary(d)) => Some(d),
        _ => None,
    };
    let field = |key: &[u8]| match info.and_then(|d| d.get(key).ok()) {
        Some(Object::String(b, _)) => Some(pdf_string(b)),
        _ => None,
    };
    doc.title = field(b"Title");
    doc.author = field(b"Author");
    doc.modified = field(b"ModDate").and_then(|d| pdf_date(&d));

    let pages = document.get_pages();
    let mut sections = Vec::new();
    let (mut empty, mut failed) = (Vec::new(), Vec::new());
    for &number in pages.keys() {
        let page = catch_unwind(AssertUnwindSafe(|| {
            let mut text = String::new();
            pdf_extract::output_doc_page(&document, &mut PlainTextOutput::new(&mut text), number)?;
            Ok::<_, pdf_extract::OutputError>(text)
        }));
        match page {
            Ok(Ok(text)) => {
                let text = collapse_blank_lines(&text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n"));
                if text.chars().filter(|c| c.is_alphanumeric()).count() < 3 {
                    empty.push(number);
                } else {
                    sections.push(format!("## Page {number}\n\n{}", text.trim_end()));
                }
            }
            _ => failed.push(number),
        }
    }
    if !pages.is_empty() && failed.len() == pages.len() {
        return Err("Jott could not read the text of any page.".to_string());
    }
    if !empty.is_empty() {
        doc.warnings.push(if empty.len() + failed.len() == pages.len() {
            "This PDF has no text layer (scanned?); Jott does not run OCR, so it imports no text.".to_string()
        } else {
            format!(
                "This PDF has no text layer on {} (scanned?); Jott does not run OCR, so those pages are empty.",
                page_list(&empty)
            )
        });
    }
    if !failed.is_empty() {
        doc.warnings.push(format!("Jott could not read the text on {} of this PDF.", page_list(&failed)));
    }
    doc.markdown = finish(sections.join("\n\n"));
    Ok(doc)
}

/// "page 3", "pages 3–5, 9".
fn page_list(pages: &[u32]) -> String {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for &p in pages {
        match ranges.last_mut() {
            Some((_, end)) if *end + 1 == p => *end = p,
            _ => ranges.push((p, p)),
        }
    }
    let parts: Vec<String> =
        ranges.iter().map(|&(a, b)| if a == b { a.to_string() } else { format!("{a}–{b}") }).collect();
    let plural = pages.len() > 1;
    format!("{} {}", if plural { "pages" } else { "page" }, parts.join(", "))
}

/// PDF text strings are UTF-16 with a byte order mark, or PDFDocEncoding, which is close enough to Latin-1 here.
fn pdf_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        let units: Vec<u16> = (0..rest.len() / 2).map(|i| u16::from_be_bytes([rest[2 * i], rest[2 * i + 1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8_lossy(rest).into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// "D:20231005143000+02'00'" → "2023-10-05T14:30:00+02:00"; without a time zone only the date is certain.
fn pdf_date(value: &str) -> Option<String> {
    let v = value.trim().strip_prefix("D:").unwrap_or(value.trim());
    let digits: String = v.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() < 8 {
        return None;
    }
    let date = format!("{}-{}-{}", &digits[..4], &digits[4..6], &digits[6..8]);
    if digits.len() < 14 {
        return Some(date);
    }
    let time = format!("{}:{}:{}", &digits[8..10], &digits[10..12], &digits[12..14]);
    let zone = &v[digits.len()..];
    let offset = match zone.chars().next() {
        Some('Z') => "Z".to_string(),
        Some(sign @ ('+' | '-')) => {
            let z: String = zone[1..].chars().filter(char::is_ascii_digit).collect();
            if z.len() < 2 {
                return Some(date);
            }
            format!("{sign}{}:{}", &z[..2], z.get(2..4).unwrap_or("00"))
        }
        _ => return Some(date),
    };
    Some(format!("{date}T{time}{offset}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in parts {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(content.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    const CORE: &str = r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/"><dc:title>Quarterly Report</dc:title><dc:creator>Ada Lovelace</dc:creator><dcterms:modified>2026-03-01T10:00:00Z</dcterms:modified></cp:coreProperties>"#;

    #[test]
    fn word_headings_lists_tables_links_and_metadata() {
        let document = r#"<w:document xmlns:w="w" xmlns:r="r"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Budget</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="berschrift3"/></w:pPr><w:r><w:t>Details</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">Plain </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r><w:r><w:tab/><w:t>A &amp; B</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Nested</w:t></w:r></w:p>
            <w:p><w:hyperlink r:id="rId9"><w:r><w:t>Jott</w:t></w:r></w:hyperlink></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>Item</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Cost</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>a|b</w:t></w:r></w:p><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>12</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:body></w:document>"#;
        let styles = r#"<w:styles xmlns:w="w"><w:style w:styleId="berschrift3"><w:name w:val="heading 3"/></w:style></w:styles>"#;
        let rels = r#"<Relationships><Relationship Id="rId9" Type="http://x/hyperlink" Target="https://example.com/a" TargetMode="External"/></Relationships>"#;
        let bytes = zip_of(&[
            ("word/document.xml", document),
            ("word/styles.xml", styles),
            ("word/_rels/document.xml.rels", rels),
            ("docProps/core.xml", CORE),
        ]);
        let doc = extract_bytes(&bytes, "docx", "C:\\x\\Report Q3.docx", "Report Q3.docx").unwrap();
        let md = &doc.markdown;
        assert!(md.starts_with("# Report\n\n## Budget\n\n### Details\n\nPlain **bold** A & B\n\n- First\n  - Nested\n\n[Jott](https://example.com/a)"), "{md}");
        assert!(md.contains("| Item | Cost |\n| --- | --- |\n| a\\|b<br>c | 12 |"), "{md}");
        assert_eq!(doc.title.as_deref(), Some("Quarterly Report"));
        assert_eq!(doc.author.as_deref(), Some("Ada Lovelace"));
        assert_eq!(doc.modified.as_deref(), Some("2026-03-01T10:00:00Z"));
        assert_eq!(doc.source_id, "report-q3");
        assert_eq!(doc.sha256.len(), 64);
    }

    fn slide(title: &str, body: &str) -> String {
        format!(
            r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p><a:p><a:pPr lvl="1"/><a:r><a:t>deeper</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:sld>"#
        )
    }

    #[test]
    fn powerpoint_slides_in_numeric_order_with_notes_and_tables() {
        let slides: Vec<(String, String)> =
            (1..=10).map(|n| (format!("ppt/slides/slide{n}.xml"), slide(&format!("Title {n}"), &format!("Point {n}")))).collect();
        let mut parts: Vec<(&str, &str)> = slides.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let table_slide = r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree><p:graphicFrame><a:graphic><a:graphicData><a:tbl>
            <a:tr><a:tc><a:txBody><a:p><a:r><a:t>Q</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>Sales</a:t></a:r></a:p></a:txBody></a:tc></a:tr>
            <a:tr><a:tc><a:txBody><a:p><a:r><a:t>Q1</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>100</a:t></a:r></a:p></a:txBody></a:tc></a:tr>
            </a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>"#;
        parts[2].1 = table_slide;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/notesSlide" Target="../notesSlides/notesSlide7.xml"/></Relationships>"#;
        let notes = r#"<p:notes xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Say this</a:t></a:r></a:p><a:p><a:r><a:t>and that</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:notes>"#;
        parts.push(("ppt/slides/_rels/slide2.xml.rels", rels));
        parts.push(("ppt/notesSlides/notesSlide7.xml", notes));
        parts.push(("docProps/core.xml", CORE));
        let doc = extract_bytes(&zip_of(&parts), "pptx", "deck.pptx", "deck.pptx").unwrap();
        let md = &doc.markdown;
        let two = md.find("## Slide 2: Title 2").unwrap();
        let ten = md.find("## Slide 10: Title 10").unwrap();
        assert!(two < ten, "{md}");
        assert!(md.contains("## Slide 2: Title 2\n\n- Point 2\n  - deeper\n\n> Notes: Say this\n> and that"), "{md}");
        assert!(md.contains("## Slide 3\n\n| Q | Sales |\n| --- | --- |\n| Q1 | 100 |"), "{md}");
        assert_eq!(doc.author.as_deref(), Some("Ada Lovelace"));
    }

    #[test]
    fn powerpoint_order_follows_the_presentation() {
        let presentation = r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId id="256" r:id="rId3"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
        let rels = r#"<Relationships><Relationship Id="rId2" Type="s" Target="slides/slide1.xml"/><Relationship Id="rId3" Type="s" Target="/ppt/slides/slide2.xml"/></Relationships>"#;
        let (one, two) = (slide("Moved", "x"), slide("Opening", "y"));
        let bytes = zip_of(&[
            ("ppt/presentation.xml", presentation),
            ("ppt/_rels/presentation.xml.rels", rels),
            ("ppt/slides/slide1.xml", &one),
            ("ppt/slides/slide2.xml", &two),
        ]);
        let md = extract_bytes(&bytes, "pptx", "d.pptx", "d.pptx").unwrap().markdown;
        assert!(md.starts_with("## Slide 1: Opening") && md.contains("## Slide 2: Moved"), "{md}");
    }

    #[test]
    fn excel_sheets_keep_values_as_written() {
        let workbook = r#"<workbook xmlns:r="r"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/><sheet name="Empty" sheetId="2" r:id="rId2"/></sheets></workbook>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="w" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="w" Target="worksheets/sheet2.xml"/></Relationships>"#;
        let shared = r#"<sst><si><t>Item</t></si><si><t>Amount</t></si><si><r><t>Rent</t></r><rPh><t>x</t></rPh></si></sst>"#;
        let sheet = r#"<worksheet><sheetData>
            <row r="2"><c r="B2" t="s"><v>0</v></c><c r="C2" t="s"><v>1</v></c><c r="D2" t="inlineStr"><is><t>Paid</t></is></c></row>
            <row r="3"><c r="B3" t="s"><v>2</v></c><c r="C3"><f>SUM(1,2)</f><v>1234.50</v></c><c r="D3" t="b"><v>1</v></c></row>
            <row r="4"><c r="B4" t="str"><f>A1</f><v>a|b</v></c><c r="C4"><v>1.0E-3</v></c></row>
            </sheetData></worksheet>"#;
        let empty = r#"<worksheet><sheetData/></worksheet>"#;
        let bytes = zip_of(&[
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/sharedStrings.xml", shared),
            ("xl/worksheets/sheet1.xml", sheet),
            ("xl/worksheets/sheet2.xml", empty),
        ]);
        let doc = extract_bytes(&bytes, "xlsx", "b.xlsx", "b.xlsx").unwrap();
        assert_eq!(
            doc.markdown,
            "## Sheet Budget\n\n| Item | Amount | Paid |\n| --- | --- | --- |\n| Rent | 1234.50 | TRUE |\n| a\\|b | 1.0E-3 |  |\n"
        );
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
    }

    #[test]
    fn excel_large_sheets_are_cut_with_a_warning() {
        let mut sheet = String::from("<worksheet><sheetData>");
        for r in 1..=1005 {
            sheet.push_str(&format!("<row><c><v>{r}</v></c></row>"));
        }
        sheet.push_str(r#"<row><c r="BZ1006"><v>9</v></c></row></sheetData></worksheet>"#);
        let workbook = r#"<workbook><sheets><sheet name="Big" r:id="rId1" xmlns:r="r"/></sheets></workbook>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="w" Target="/xl/worksheets/big.xml"/></Relationships>"#;
        let bytes = zip_of(&[("xl/workbook.xml", workbook), ("xl/_rels/workbook.xml.rels", rels), ("xl/worksheets/big.xml", &sheet)]);
        let doc = extract_bytes(&bytes, "xlsx", "b.xlsx", "b.xlsx").unwrap();
        assert_eq!(doc.markdown.lines().count(), 2 + 1001);
        assert_eq!(doc.warnings.len(), 1);
        assert!(doc.warnings[0].contains("“Big”") && doc.warnings[0].contains("6 more rows"), "{:?}", doc.warnings);
    }

    #[test]
    fn html_drops_scripts_and_keeps_structure() {
        let page = r#"<!doctype html><html><head><title>My &amp; Page</title>
            <meta name="author" content="Grace Hopper"><meta property="article:modified_time" content="2026-01-02T03:04:05+01:00">
            <script>var secret = 1;</script><style>p{}</style></head><body>
            <nav><a href="/home">Home</a></nav>
            <h1>Heading</h1><p>See <a href="https://example.com/x">the docs</a>.</p>
            <ul><li>one</li><li>two</li></ul>
            <table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1</td><td>2</td></tr></tbody></table>
            <script>alert('x')</script><footer>Footer text</footer></body></html>"#;
        let doc = extract_bytes(page.as_bytes(), "html", "https://www.example.com/docs/page.html", "page.html").unwrap();
        let md = &doc.markdown;
        assert!(!md.contains("secret") && !md.contains("alert") && !md.contains("Footer") && !md.contains("Home"), "{md}");
        assert!(md.contains("# Heading"), "{md}");
        assert!(md.contains("[the docs](https://example.com/x)"), "{md}");
        assert!(md.contains("- one\n- two"), "{md}");
        assert!(md.contains("| A | B |") && md.contains("| 1 | 2 |"), "{md}");
        assert!(!md.contains("\n\n\n"), "{md}");
        assert_eq!(doc.title.as_deref(), Some("My & Page"));
        assert_eq!(doc.author.as_deref(), Some("Grace Hopper"));
        assert_eq!(doc.modified.as_deref(), Some("2026-01-02T03:04:05+01:00"));
        assert_eq!(doc.source_id, "example-com-docs-page-html");
    }

    #[test]
    fn markdown_strips_bom_and_crlf_and_reads_the_title() {
        let bytes = "\u{feff}---\r\ntitle: \"Front Title\"\r\n---\r\n# Heading\r\nText\r\n".as_bytes();
        let doc = extract_bytes(bytes, "md", "C:\\n\\Note.md", "Note.md").unwrap();
        assert_eq!(doc.markdown, "---\ntitle: \"Front Title\"\n---\n# Heading\nText\n");
        assert_eq!(doc.title.as_deref(), Some("Front Title"));
        let plain = extract_bytes(b"# Only heading\nx", "txt", "a.txt", "a.txt").unwrap();
        assert_eq!(plain.title.as_deref(), Some("Only heading"));
        let latin = extract_bytes(b"Gr\xfc\xdfe", "txt", "a.txt", "a.txt").unwrap();
        assert_eq!(latin.markdown, "Grüße");
        assert_eq!(latin.warnings.len(), 1);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Report Q3 – Überblick"), "report-q3-ueberblick");
        assert_eq!(slug("***"), "source");
        assert_eq!(slug(&"a".repeat(60)).len(), 48);
        assert_eq!(slug(&format!("{}-b", "a".repeat(47))), "a".repeat(47));
    }

    #[test]
    fn kinds_from_content_types() {
        assert_eq!(kind_for_content_type(Some("text/html; charset=utf-8"), "https://x.org/a"), Some("html"));
        assert_eq!(kind_for_content_type(Some("application/pdf"), "https://x.org/a"), Some("pdf"));
        assert_eq!(kind_for_content_type(Some("text/plain"), "https://x.org/README.md"), Some("md"));
        assert_eq!(kind_for_content_type(Some("text/plain"), "https://x.org/a"), Some("txt"));
        assert_eq!(kind_for_content_type(Some("application/octet-stream"), "https://x.org/f.PDF?x=1"), Some("pdf"));
        assert_eq!(kind_for_content_type(None, "https://x.org/a.htm"), Some("html"));
        assert_eq!(kind_for_content_type(Some("image/png"), "https://x.org/a.png"), None);
        assert!(supported(Path::new("C:\\a\\B.DOCX")) && !supported(Path::new("a.doc")));
    }

    #[test]
    fn broken_files_give_a_sentence_not_a_panic() {
        for kind in ["pdf", "docx", "pptx", "xlsx"] {
            let err = extract_bytes(b"not a document at all", kind, "x", "x.bin").unwrap_err();
            assert!(err.starts_with("Could not read x.bin: "), "{err}");
        }
    }

    #[test]
    fn pdf_pages_and_info() {
        use pdf_extract::{Dictionary, Document, Object, Stream};
        let name = |n: &str| Object::Name(n.as_bytes().to_vec());
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut font = Dictionary::new();
        font.set("Type", name("Font"));
        font.set("Subtype", name("Type1"));
        font.set("BaseFont", name("Helvetica"));
        let font_id = doc.add_object(font);
        let mut fonts = Dictionary::new();
        fonts.set("F1", Object::Reference(font_id));
        let mut resources = Dictionary::new();
        resources.set("Font", Object::Dictionary(fonts));
        let resources_id = doc.add_object(resources);
        let mut kids = Vec::new();
        for content in ["BT /F1 24 Tf 72 700 Td (Hello first page) Tj ET", ""] {
            let content_id = doc.add_object(Stream::new(Dictionary::new(), content.as_bytes().to_vec()));
            let mut page = Dictionary::new();
            page.set("Type", name("Page"));
            page.set("Parent", Object::Reference(pages_id));
            page.set("Contents", Object::Reference(content_id));
            page.set("Resources", Object::Reference(resources_id));
            page.set("MediaBox", Object::Array(vec![0.into(), 0.into(), 612.into(), 792.into()]));
            kids.push(Object::Reference(doc.add_object(page)));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", name("Pages"));
        pages.set("Count", Object::Integer(kids.len() as i64));
        pages.set("Kids", Object::Array(kids));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", name("Catalog"));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(catalog);
        let mut info = Dictionary::new();
        info.set("Title", Object::string_literal("PDF Title"));
        info.set("Author", Object::string_literal("Alan Turing"));
        info.set("ModDate", Object::string_literal("D:20250102030405+01'00'"));
        let info_id = doc.add_object(info);
        doc.trailer.set("Root", Object::Reference(catalog_id));
        doc.trailer.set("Info", Object::Reference(info_id));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();

        let out = extract_bytes(&bytes, "pdf", "C:\\p.pdf", "p.pdf").unwrap();
        assert!(out.markdown.starts_with("## Page 1\n\nHello first page"), "{}", out.markdown);
        assert!(!out.markdown.contains("## Page 2"), "{}", out.markdown);
        assert_eq!(out.warnings.len(), 1);
        assert!(out.warnings[0].contains("on page 2 "), "{:?}", out.warnings);
        assert_eq!(out.title.as_deref(), Some("PDF Title"));
        assert_eq!(out.author.as_deref(), Some("Alan Turing"));
        assert_eq!(out.modified.as_deref(), Some("2025-01-02T03:04:05+01:00"));
    }

    #[test]
    fn zip_bombs_are_refused() {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("word/document.xml", options).unwrap();
        let block = vec![b' '; 1024 * 1024];
        for _ in 0..51 {
            writer.write_all(&block).unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        let err = extract_bytes(&bytes, "docx", "x", "x.docx").unwrap_err();
        assert!(err.contains("zip bomb"), "{err}");
    }
}
