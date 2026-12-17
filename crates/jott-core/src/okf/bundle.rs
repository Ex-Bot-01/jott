//! OKF bundles: a folder whose `index.md` declares `okf_version`. Finding them, creating one, checking one the way the
//! official validator (`validate.py` of the `okf-convert` skill) does, and keeping its `index.md` listings and `log.md`
//! in the shape that skill's `render.py` writes, so Jott and the skill can manage the same bundle.
//!
//! A bundle is never the vault root: note-processor writes `INDEX.md` there, which on Windows is the same file as OKF's
//! `index.md`. A nested `index.md` is an ordinary note to np, so a bundle lives in a folder of the vault.

use crate::chat::okf::yaml_escape;
use crate::chat::okf_fields::parse_time;
use crate::vault::files::write_note;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use walkdir::{DirEntry, WalkDir};
use yaml_rust2::{Yaml, YamlLoader};

/// The line render.py puts into an `index.md` it manages. Without it, a sub-folder's `index.md` is somebody's own.
pub const INDEX_MARKER: &str = "<!-- okf-convert:generated-index -->";

const OKF_VERSION: &str = "0.3";
const STATUSES: [&str; 3] = ["draft", "stable", "deprecated"];
/// The frontmatter keys OKF defines; any other key should be named `x-<org>-<name>` (§4.1). As validate.py lists them.
const KNOWN_KEYS: [&str; 18] = [
    "type", "title", "description", "resource", "tags", "sources", "usage_window", "generated", "verified", "status",
    "superseded_by", "stale_after", "runtime", "parameters", "computation", "executor", "attester", "timestamp",
];
const ROOT_REFUSED: &str = "A bundle cannot be the vault itself: note-processor writes INDEX.md at the vault root, which on \
     Windows is the same file as OKF's index.md, so choose a folder inside the vault, for example \"knowledge\".";

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bundle {
    /// Folder, vault-relative, e.g. "knowledge" or "work/kb". Never "" from init_bundle (find_bundles may report "" if
    /// a root index.md declares okf_version).
    pub rel: String,
    pub okf_version: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub license: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBundle {
    pub folder: String,
    pub title: String,
    pub description: String,
    pub license: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// Vault-relative.
    pub path: String,
    /// 0 when the finding is about the bundle rather than a line.
    pub line: usize,
    /// "error", "warning" or "info".
    pub level: &'static str,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub bundle: String,
    pub okf_version: Option<String>,
    pub concepts: usize,
    pub files_checked: usize,
    pub errors: usize,
    pub warnings: usize,
    pub info: usize,
    pub findings: Vec<Finding>,
}

/// Every bundle in the vault (folders whose index.md frontmatter has okf_version), sorted by rel. Nested bundles are
/// reported too; dot-folders are not part of any bundle (§3.2), so they are not searched.
pub fn find_bundles(root: &Path) -> Vec<Bundle> {
    let mut out = Vec::new();
    for entry in WalkDir::new(root).into_iter().filter_entry(|e| e.depth() == 0 || !hidden(e)).flatten() {
        if !entry.file_type().is_dir() {
            continue;
        }
        let Some(rel) = rel_of(root, entry.path()) else { continue };
        if let Some(bundle) = bundle_at(root, &rel) {
            out.push(bundle);
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// The innermost bundle whose folder contains the note `rel` (a file path), if any.
pub fn bundle_for(root: &Path, rel: &str) -> Option<Bundle> {
    let rel = clean_rel(rel).ok()?;
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() || parts.iter().any(|s| s.starts_with('.')) {
        return None;
    }
    let dirs = &parts[..parts.len() - 1];
    (0..=dirs.len()).rev().find_map(|depth| bundle_at(root, &dirs[..depth].join("/")))
}

/// Create a bundle in `new.folder` (created if missing). `today` is "YYYY-MM-DD". Errors are one human sentence.
pub fn init_bundle(root: &Path, new: &NewBundle, today: &str) -> Result<Bundle, String> {
    let folder = clean_rel(&new.folder)?;
    if folder.is_empty() {
        return Err(ROOT_REFUSED.to_string());
    }
    if folder.split('/').any(|s| s.starts_with('.')) {
        return Err(format!("\"{folder}\" is inside a folder whose name starts with a dot, which OKF leaves out of every bundle; choose another folder."));
    }
    let parts: Vec<&str> = folder.split('/').collect();
    for depth in (0..parts.len()).rev() {
        let outer = parts[..depth].join("/");
        if bundle_at(root, &outer).is_some() {
            let name = if outer.is_empty() { "the vault root".to_string() } else { format!("\"{outer}\"") };
            return Err(format!("\"{folder}\" is inside the bundle at {name}; add notes to that bundle instead, or choose a folder outside it."));
        }
    }
    let title = one_line(&new.title, "title")?;
    let description = one_line(&new.description, "description")?;
    let license = match new.license.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(license) => Some(one_line(license, "license")?),
    };
    if !is_date(today.as_bytes()) {
        return Err(format!("\"{today}\" is not a date written as YYYY-MM-DD."));
    }
    let dir = abs(root, &folder);
    if dir.exists() && !dir.is_dir() {
        return Err(format!("\"{folder}\" is a file, not a folder."));
    }

    let mut front = format!(
        "okf_version: \"{OKF_VERSION}\"\ntitle: \"{}\"\ndescription: \"{}\"\n",
        yaml_escape(&title),
        yaml_escape(&description)
    );
    if let Some(license) = &license {
        front.push_str(&format!("license: \"{}\"\n", yaml_escape(license)));
    }
    let index = join(&folder, "index.md");
    let text = match read_text(&abs(root, &index)) {
        None => format!("---\n{front}---\n\n# {title}\n\n{INDEX_MARKER}\n"),
        Some(existing) => {
            let (bom, body) = split_bom(&existing);
            if let Some((start, end, _)) = front_span(body) {
                let block = body[start..end].replace("\r\n", "\n");
                let declares = matches!(parse_block(&block), Ok(meta) if field(&meta, "okf_version").is_some());
                return Err(if declares {
                    format!("\"{folder}\" is already a bundle.")
                } else {
                    format!("{index} already has frontmatter, and index.md is reserved in OKF for the bundle's listing; rename that note first.")
                });
            }
            let nl = newline_of(body);
            format!("{bom}---{nl}{}---{nl}{nl}{body}", front.replace('\n', nl))
        }
    };
    write(root, &index, &text)?;
    append_log(root, &folder, today, &["**Creation**: Bundle created with Jott.".to_string()])?;
    refresh_indexes(root, &folder)?;
    bundle_at(root, &folder).ok_or_else(|| format!("{index} was written but does not read back as a bundle."))
}

/// Check the bundle like the official validator does, for the rules that do not need Attested Computation. `now_ms`
/// decides staleness.
pub fn check_bundle(root: &Path, bundle_rel: &str, now_ms: i64) -> Result<Report, String> {
    let bundle = clean_rel(bundle_rel)?;
    let dir = abs(root, &bundle);
    if !dir.is_dir() {
        return Err(format!("There is no folder \"{bundle}\" in the vault."));
    }
    let index = dir.join("index.md");
    let version = read_text(&index).and_then(|text| match split_front(&normalized(&text)) {
        Front::Ok { meta, .. } => field(&meta, "okf_version").cloned(),
        _ => None,
    });
    // §6.2: a bundle of 0.2 or earlier, or without a version, may resolve a bare path field from the bundle root.
    let declared = version.as_ref().and_then(|v| version_tuple(&py_str(v)));
    let mut checker = Checker {
        bundle: bundle.clone(),
        dir: dir.clone(),
        now: now_ms.div_euclid(1000),
        root_fallback: declared.is_none_or(|v| v <= vec![0, 2]),
        findings: Vec::new(),
    };
    if !index.is_file() {
        checker.warn("", 0, "W125", "add a bundle-root index.md with okf_version: \"0.3\" (section 8.1)".to_string());
    }
    let mut files_checked = 0;
    let mut concepts = 0;
    for rel in bundle_files(&dir) {
        files_checked += 1;
        let text = normalized(&read_text(&abs(&dir, &rel)).unwrap_or_default());
        match rel.rsplit('/').next().unwrap_or(&rel) {
            "index.md" => checker.check_index(&rel, &text),
            "log.md" => checker.check_log(&rel, &text),
            _ => {
                if checker.check_markdown(&rel, &text) {
                    concepts += 1;
                }
            }
        }
    }
    let count = |level: &str| checker.findings.iter().filter(|f| f.level == level).count();
    Ok(Report {
        bundle,
        okf_version: version.as_ref().map(py_str),
        concepts,
        files_checked,
        errors: count("error"),
        warnings: count("warning"),
        info: count("info"),
        findings: checker.findings.clone(),
    })
}

/// Regenerate index.md files the way render.py does: root index.md keeps its frontmatter (adds okf_version "0.3" if
/// missing) and a hand-written body (no marker) stays untouched; sub-folder index.md files are written only when
/// absent or containing INDEX_MARKER. Returns the vault-relative paths written (unchanged files not written, not
/// listed). A nested bundle keeps its own listing, so its concepts are not listed here.
pub fn refresh_indexes(root: &Path, bundle_rel: &str) -> Result<Vec<String>, String> {
    let bundle = clean_rel(bundle_rel)?;
    if bundle.is_empty() {
        return Err(ROOT_REFUSED.to_string());
    }
    let dir = abs(root, &bundle);
    if !dir.is_dir() {
        return Err(format!("There is no folder \"{bundle}\" in the vault."));
    }
    let concepts = concepts_of(&dir);
    let mut dirs: BTreeSet<Vec<String>> = BTreeSet::from([Vec::new()]);
    for concept in &concepts {
        let parts: Vec<String> = concept.id.split('/').map(String::from).collect();
        for depth in 1..parts.len() {
            dirs.insert(parts[..depth].to_vec());
        }
    }
    let mut written = Vec::new();
    for parts in dirs {
        let prefix = parts.join("/");
        let listing = render_index(&prefix, &concepts);
        if prefix.is_empty() {
            let listing = listing.unwrap_or_else(|| format!("{INDEX_MARKER}\n"));
            if update_root_index(root, &bundle, &listing)? {
                written.push(join(&bundle, "index.md"));
            }
            continue;
        }
        let Some(listing) = listing else { continue };
        let rel = join(&join(&bundle, &prefix), "index.md");
        let mut nl = "\n";
        if let Some(existing) = read_text(&abs(root, &rel)) {
            if !existing.contains(INDEX_MARKER) || normalized(&existing).trim() == listing.trim() {
                continue;
            }
            nl = newline_of(&existing);
        }
        write(root, &rel, &format!("{}\n", listing.trim_matches('\n')).replace('\n', nl))?;
        written.push(rel);
    }
    Ok(written)
}

/// Add entries under today's `## YYYY-MM-DD` heading of the bundle's log.md (newest first; create the file with
/// "# Bundle history" if missing). Entries not starting with "* " get it. Never touch fenced code.
pub fn append_log(root: &Path, bundle_rel: &str, today: &str, entries: &[String]) -> Result<(), String> {
    let bundle = clean_rel(bundle_rel)?;
    if !is_date(today.as_bytes()) {
        return Err(format!("\"{today}\" is not a date written as YYYY-MM-DD."));
    }
    // One entry is one line: a line break inside it would end the bullet.
    let bullets: Vec<String> = entries
        .iter()
        .map(|e| e.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "))
        .filter(|e| !e.is_empty())
        .map(|e| if e.starts_with("* ") { e } else { format!("* {e}") })
        .collect();
    if bullets.is_empty() {
        return Ok(());
    }
    if !abs(root, &bundle).is_dir() {
        return Err(format!("There is no folder \"{bundle}\" in the vault."));
    }
    let rel = join(&bundle, "log.md");
    let existing = read_text(&abs(root, &rel));
    let (bom, nl, text) = match &existing {
        Some(text) => {
            let (bom, body) = split_bom(text);
            (bom, newline_of(body), body.replace("\r\n", "\n"))
        }
        None => ("", "\n", "# Bundle history\n".to_string()),
    };
    let mut lines: Vec<String> = text.trim_end_matches('\n').split('\n').map(String::from).collect();
    let heading = format!("## {today}");
    let mut fence = false;
    let mut first = None;
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fence = !fence;
        } else if !fence && is_date_heading(line) {
            first = Some(i);
            break;
        }
    }
    match first {
        Some(i) if lines[i].trim() == heading => {
            let mut at = i + 1;
            while at < lines.len() && lines[at].trim().is_empty() {
                at += 1;
            }
            lines.splice(at..at, bullets);
        }
        _ => {
            let mut block = vec![heading, String::new()];
            block.extend(bullets);
            block.push(String::new());
            match first {
                Some(i) => {
                    lines.splice(i..i, block);
                }
                None => {
                    lines.push(String::new());
                    lines.extend(block);
                }
            }
        }
    }
    let out = format!("{}\n", lines.join("\n").trim_end_matches('\n')).replace('\n', nl);
    write(root, &rel, &format!("{bom}{out}"))
}

// ---- reading bundles ------------------------------------------------------------------------------------------------

fn bundle_at(root: &Path, rel: &str) -> Option<Bundle> {
    let meta = declared(&abs(root, rel))?;
    let text = |key: &str| field(&meta, key).and_then(scalar);
    Some(Bundle {
        rel: rel.to_string(),
        okf_version: field(&meta, "okf_version").map(py_str),
        title: text("title"),
        description: text("description"),
        license: text("license"),
    })
}

/// The root index.md's frontmatter, when the folder is a bundle.
fn declared(dir: &Path) -> Option<Yaml> {
    let text = read_text(&dir.join("index.md"))?;
    let Front::Ok { meta, .. } = split_front(&normalized(&text)) else { return None };
    (!blank(field(&meta, "okf_version"))).then_some(meta)
}

/// The bundle's `.md` files, bundle-relative and sorted, without dot paths (§3.2) and without nested bundles, which
/// answer for themselves.
fn bundle_files(dir: &Path) -> Vec<String> {
    let walker = WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !(hidden(e) || (e.file_type().is_dir() && declared(e.path()).is_some())));
    let mut out: Vec<String> = walker
        .flatten()
        .filter(|e| e.file_type().is_file() && e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(".md"))
        .filter_map(|e| rel_of(dir, e.path()))
        .collect();
    out.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    out
}

struct Concept {
    id: String,
    kind: String,
    title: Option<String>,
    description: String,
    status: Option<String>,
}

fn concepts_of(dir: &Path) -> Vec<Concept> {
    let mut out = Vec::new();
    for rel in bundle_files(dir) {
        let name = rel.rsplit('/').next().unwrap_or(&rel);
        if name == "index.md" || name == "log.md" {
            continue;
        }
        let Some(text) = read_text(&abs(dir, &rel)) else { continue };
        let Front::Ok { meta, .. } = split_front(&normalized(&text)) else { continue };
        let Some(kind) = truthy_text(field(&meta, "type")) else { continue };
        if kind.trim().is_empty() {
            continue;
        }
        let description = truthy_text(field(&meta, "description")).unwrap_or_default();
        out.push(Concept {
            id: rel[..rel.len() - 3].to_string(),
            kind,
            title: truthy_text(field(&meta, "title")),
            description: description.split_whitespace().collect::<Vec<_>>().join(" "),
            status: truthy_text(field(&meta, "status")),
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

// ---- indexes, as render.py writes them ------------------------------------------------------------------------------

fn render_index(prefix: &str, concepts: &[Concept]) -> Option<String> {
    let lead = if prefix.is_empty() { String::new() } else { format!("{prefix}/") };
    let mut local: Vec<(&str, &Concept)> = Vec::new();
    let mut subdirs: BTreeMap<&str, Vec<&Concept>> = BTreeMap::new();
    for concept in concepts {
        let Some(rest) = concept.id.strip_prefix(&lead) else { continue };
        match rest.split_once('/') {
            Some((first, _)) => subdirs.entry(first).or_default().push(concept),
            None => local.push((rest, concept)),
        }
    }
    if local.is_empty() && subdirs.is_empty() {
        return None;
    }
    let mut out = vec![INDEX_MARKER.to_string(), String::new()];
    let mut by_type: BTreeMap<&str, Vec<(&str, &Concept)>> = BTreeMap::new();
    for (name, concept) in local {
        by_type.entry(concept.kind.as_str()).or_default().push((name, concept));
    }
    for (kind, mut entries) in by_type {
        out.push(format!("# {kind}\n"));
        entries.sort_by_key(|(name, c)| c.title.clone().unwrap_or_else(|| name.to_string()).to_lowercase());
        for (name, concept) in entries {
            let title = concept.title.clone().unwrap_or_else(|| name.replace(['-', '_'], " "));
            let status = match concept.status.as_deref() {
                Some(status) if status != "stable" => format!(" ({status})"),
                _ => String::new(),
            };
            let description =
                if concept.description.is_empty() { String::new() } else { format!(" - {}", concept.description) };
            out.push(format!("* [{title}]({}){status}{description}", link_path(&format!("{name}.md"))));
        }
        out.push(String::new());
    }
    if !subdirs.is_empty() {
        out.push("# Directories\n".to_string());
        for (name, inside) in subdirs {
            let types: BTreeSet<&str> = inside.iter().map(|c| c.kind.as_str()).collect();
            let count = inside.len();
            out.push(format!(
                "* [{}]({}) - {count} concept{}: {}",
                title_case(&name.replace(['-', '_'], " ")),
                link_path(&format!("{name}/index.md")),
                if count == 1 { "" } else { "s" },
                types.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        out.push(String::new());
    }
    Some(out.join("\n"))
}

/// The root index.md with `listing` under its title. Frontmatter lines stay as they are, with `okf_version` added
/// first when missing; a body without the marker is the person's and stays byte for byte. True when written.
fn update_root_index(root: &Path, bundle: &str, listing: &str) -> Result<bool, String> {
    let rel = join(bundle, "index.md");
    let existing = read_text(&abs(root, &rel));
    let (bom, text) = split_bom(existing.as_deref().unwrap_or(""));
    let nl = newline_of(text);
    let span = front_span(text);
    let meta = match span {
        Some((start, end, _)) => Some(parse_block(&text[start..end].replace("\r\n", "\n")).map_err(|_| {
            format!("{rel} starts with frontmatter that is not a YAML mapping; fix it before Jott updates the bundle's indexes.")
        })?),
        None => None,
    };
    let missing = meta.as_ref().is_none_or(|m| field(m, "okf_version").is_none());
    let old_body = match span {
        Some((_, _, body)) => text[body..].replace("\r\n", "\n"),
        None => text.replace("\r\n", "\n"),
    };
    let keep_body = existing.is_some() && !old_body.trim().is_empty() && !old_body.contains(INDEX_MARKER);
    let title = meta
        .as_ref()
        .and_then(|m| truthy_text(field(m, "title")))
        .unwrap_or_else(|| title_case(&bundle.rsplit('/').next().unwrap_or(bundle).replace(['-', '_'], " ")));
    let new_body = if keep_body { old_body.clone() } else { format!("# {title}\n\n{listing}") };
    if !missing && old_body.trim() == new_body.trim() {
        return Ok(false);
    }
    let version_line = format!("okf_version: \"{OKF_VERSION}\"{nl}");
    let front = match span {
        Some((start, _, body)) => {
            let mut front = text[..body].to_string();
            if missing {
                front.insert_str(start, &version_line);
            }
            if !front.ends_with('\n') {
                front.push_str(nl);
            }
            front
        }
        None => format!("---{nl}{version_line}---{nl}"),
    };
    let body = match (keep_body, span) {
        (true, Some((_, _, body))) => text[body..].to_string(),
        (true, None) => format!("{nl}{text}"),
        (false, _) => format!("{nl}{}{nl}", new_body.trim_matches('\n').replace('\n', nl)),
    };
    write(root, &rel, &format!("{bom}{front}{body}"))?;
    Ok(true)
}

// ---- checking, as validate.py does ----------------------------------------------------------------------------------

struct Checker {
    bundle: String,
    dir: PathBuf,
    now: i64,
    root_fallback: bool,
    findings: Vec<Finding>,
}

/// Where a link target or path field lands (§6).
#[derive(PartialEq)]
enum Target {
    External,
    Found,
    /// Only from the bundle root, through the v0.2 fallback.
    Fallback,
    Missing,
    /// A body link that climbs out of the bundle.
    Outside,
}

impl Checker {
    fn add(&mut self, rel: &str, line: usize, level: &'static str, code: &str, message: String) {
        let path = if rel.is_empty() { self.bundle.clone() } else { join(&self.bundle, rel) };
        self.findings.push(Finding { path, line, level, code: code.to_string(), message });
    }
    fn error(&mut self, rel: &str, line: usize, code: &str, message: String) {
        self.add(rel, line, "error", code, message);
    }
    fn warn(&mut self, rel: &str, line: usize, code: &str, message: String) {
        self.add(rel, line, "warning", code, message);
    }
    fn info(&mut self, rel: &str, line: usize, code: &str, message: String) {
        self.add(rel, line, "info", code, message);
    }

    /// Split the frontmatter and report the two conformance failures any block can have.
    fn frontmatter(&mut self, rel: &str, text: &str) -> Front {
        let front = split_front(text);
        match &front {
            Front::Duplicate { line, key } => {
                let key = if key.is_empty() { "a key".to_string() } else { format!("the key '{key}'") };
                self.error(rel, *line, "E007", format!("frontmatter repeats {key}; keys must be unique (section 4)"));
            }
            Front::Unclosed | Front::Invalid(_) | Front::NotMapping => {
                let state = match &front {
                    Front::Unclosed => "the closing --- line is missing".to_string(),
                    Front::Invalid(info) => format!("invalid YAML ({info})"),
                    _ => "frontmatter is not a YAML mapping".to_string(),
                };
                self.error(rel, 1, "E002", format!("frontmatter does not parse as a YAML mapping: {state} (section 4)"));
            }
            Front::Absent | Front::Ok { .. } => {}
        }
        front
    }

    fn check_index(&mut self, rel: &str, text: &str) {
        if rel != "index.md" {
            if starts_with_front(text) {
                self.error(rel, 1, "E004", "an index.md below the bundle root has no frontmatter (section 8)".to_string());
            }
            return;
        }
        let meta = match self.frontmatter(rel, text) {
            Front::Absent => {
                self.warn(rel, 1, "W125", "give the root index.md frontmatter with okf_version: \"0.3\" (section 8.1)".to_string());
                return;
            }
            Front::Ok { meta, .. } => meta,
            _ => return,
        };
        match field(&meta, "okf_version") {
            v if blank(v) => self.warn(rel, 1, "W125", "add okf_version: \"0.3\" to the root index.md (section 8.1)".to_string()),
            Some(Yaml::String(_)) => {}
            Some(v) => self.warn(
                rel,
                1,
                "W117",
                format!("quote okf_version as a string, for example \"0.3\" (section 8.1); found {}", repr(v)),
            ),
            None => {}
        }
        if let Some(Yaml::String(license)) = field(&meta, "license") {
            if !is_spdx(license) && self.resolve(rel, license, true) == Target::Missing {
                self.warn(rel, 1, "W116", format!("license '{license}' is not an SPDX expression or a file in the bundle (section 8.1)"));
            }
        }
    }

    fn check_log(&mut self, rel: &str, text: &str) {
        if starts_with_front(text) {
            self.error(rel, 1, "E006", "log.md has no frontmatter (section 9)".to_string());
        }
        let mut dates: Vec<(usize, String)> = Vec::new();
        for (i, line) in text.split('\n').enumerate() {
            let Some(heading) = line.strip_prefix("## ") else { continue };
            let heading = heading.trim();
            if is_date(heading.as_bytes()) {
                dates.push((i + 1, heading.to_string()));
            } else {
                self.error(rel, i + 1, "E005", format!("a log.md date heading must be YYYY-MM-DD (section 9); found '{heading}'"));
            }
        }
        for pair in dates.windows(2) {
            let ((_, newer), (line, older)) = (&pair[0], &pair[1]);
            if older > newer {
                self.warn(rel, *line, "W118", format!("log.md puts the newest date first (section 9); {older} follows {newer}"));
            }
        }
    }

    /// True when the file is a concept.
    fn check_markdown(&mut self, rel: &str, text: &str) -> bool {
        let (meta, body, body_line) = match self.frontmatter(rel, text) {
            Front::Absent => {
                self.warn(rel, 1, "W120", "not a concept: the file has no frontmatter (section 3.2)".to_string());
                return false;
            }
            Front::Ok { meta, body, body_line } => (meta, body, body_line),
            _ => return false,
        };
        if !matches!(field(&meta, "type"), Some(Yaml::String(kind)) if !kind.trim().is_empty()) {
            self.warn(rel, 1, "W120", "not a concept: the frontmatter has no non-empty type (section 3.2)".to_string());
            return false;
        }
        for key in ["type", "title", "description", "status"] {
            if let Some(value) = field(&meta, key) {
                if !matches!(value, Yaml::String(_)) {
                    let message = format!("quote {key}: it parses as {}, not a string (section 4)", type_name(value));
                    self.warn(rel, 1, "W117", message);
                }
            }
        }
        self.check_tags(rel, &meta);
        self.check_lifecycle(rel, &meta);
        let generated_at = self.check_generated(rel, &meta);
        self.check_verified(rel, &meta, generated_at);
        let source_ids = self.check_sources(rel, &meta);
        self.check_stale_after(rel, &meta);
        if let Some(resource) = field(&meta, "resource").filter(|v| !blank(Some(v))) {
            self.check_path_field(rel, "resource", resource);
        }
        self.check_body(rel, &body, body_line, &source_ids);
        if let Yaml::Hash(map) = &meta {
            let mut unknown: Vec<String> =
                map.keys().map(py_str).filter(|k| !KNOWN_KEYS.contains(&k.as_str()) && !k.starts_with("x-")).collect();
            unknown.sort();
            if !unknown.is_empty() {
                let message = format!("extension keys without the x- prefix: {} (section 4.1)", unknown.join(", "));
                self.info(rel, 1, "I203", message);
            }
        }
        true
    }

    fn check_tags(&mut self, rel: &str, meta: &Yaml) {
        match field(meta, "tags") {
            Some(Yaml::String(tags)) if !tags.trim().is_empty() => {
                let hint = if tags.contains(',') { format!("; consumers read it as the single tag '{tags}'") } else { String::new() };
                self.warn(rel, 1, "W110", format!("write tags as a YAML list (sections 4.1 and 11.2){hint}"));
            }
            None | Some(Yaml::String(_)) | Some(Yaml::Array(_)) => {}
            Some(_) => self.warn(rel, 1, "W110", "write tags as a YAML list of strings (section 4.1)".to_string()),
        }
    }

    fn check_lifecycle(&mut self, rel: &str, meta: &Yaml) {
        let status = field(meta, "status");
        if !blank(status) && !matches!(status, Some(Yaml::String(s)) if STATUSES.contains(&s.as_str())) {
            let found = status.map(repr).unwrap_or_default();
            let message = format!("status is draft, stable, or deprecated; consumers treat {found} as not current (section 5.4)");
            self.warn(rel, 1, "W105", message);
        }
        let Some(superseded_by) = field(meta, "superseded_by").filter(|v| !blank(Some(v))) else { return };
        if !matches!(status, Some(Yaml::String(s)) if s == "deprecated") {
            self.warn(rel, 1, "W123", "superseded_by has a meaning only with status: deprecated (section 5.4)".to_string());
        }
        self.check_path_field(rel, "superseded_by", superseded_by);
    }

    fn check_generated(&mut self, rel: &str, meta: &Yaml) -> Option<i64> {
        let generated = field(meta, "generated");
        if blank(generated) {
            return None;
        }
        let generated = generated?;
        if !matches!(generated, Yaml::Hash(_)) || blank(field(generated, "by")) {
            self.warn(rel, 1, "W102", "generated is a mapping with a by field (section 5.2)".to_string());
            return None;
        }
        self.check_actor(rel, "generated.by", field(generated, "by"));
        let at = field(generated, "at").filter(|v| !blank(Some(v)))?;
        let moment = self.check_timestamp(rel, "generated.at", at);
        if moment.is_some() && is_date(py_str(at).as_bytes()) {
            let message = "write generated.at as a date-time, because consumers compare it with verified[].at (section 5)";
            self.warn(rel, 1, "W122", message.to_string());
        }
        moment
    }

    fn check_verified(&mut self, rel: &str, meta: &Yaml, generated_at: Option<i64>) {
        let mut times = Vec::new();
        for (i, event) in as_list(field(meta, "verified")).into_iter().enumerate() {
            let name = format!("verified[{i}]");
            if !matches!(event, Yaml::Hash(_)) || blank(field(event, "by")) || blank(field(event, "at")) {
                self.warn(rel, 1, "W104", format!("{name} needs by and at; consumers ignore it (section 5.2)"));
                continue;
            }
            self.check_actor(rel, &format!("{name}.by"), field(event, "by"));
            let at = field(event, "at").expect("checked above");
            if let Some(moment) = self.check_timestamp(rel, &format!("{name}.at"), at) {
                times.push(moment);
                if is_date(py_str(at).as_bytes()) {
                    let message =
                        format!("write {name}.at as a date-time, because consumers compare it with generated.at (section 5)");
                    self.warn(rel, 1, "W122", message);
                }
            }
        }
        if let Some(generated) = generated_at {
            if !times.is_empty() && times.iter().all(|t| *t < generated) {
                let message = "no verification is current: each verified event is older than generated.at, so consumers \
                               read the concept as unverified (section 5.3)";
                self.info(rel, 1, "I204", message.to_string());
            }
        }
    }

    fn check_sources(&mut self, rel: &str, meta: &Yaml) -> HashSet<String> {
        let mut ids = HashSet::new();
        let shared_window = field(meta, "usage_window");
        if let Some(window) = shared_window.filter(|v| !blank(Some(v))) {
            self.check_window(rel, "usage_window", window);
        }
        for (i, entry) in as_list(field(meta, "sources")).into_iter().enumerate() {
            let name = format!("sources[{i}]");
            if !matches!(entry, Yaml::Hash(_)) || blank(field(entry, "resource")) {
                self.warn(rel, 1, "W106", format!("{name} needs a resource; consumers ignore it (section 5.1)"));
                continue;
            }
            if let Some(id) = field(entry, "id").filter(|v| !blank(Some(v))) {
                let id = py_str(id);
                if ids.contains(&id) {
                    self.warn(rel, 1, "W107", format!("{name}.id '{id}' is not unique (section 5.1)"));
                }
                ids.insert(id);
            }
            if !blank(field(entry, "author")) {
                self.check_actor(rel, &format!("{name}.author"), field(entry, "author"));
            }
            if let Some(modified) = field(entry, "last_modified").filter(|v| !blank(Some(v))) {
                self.check_timestamp(rel, &format!("{name}.last_modified"), modified);
            }
            if let Some(window) = field(entry, "usage_window").filter(|v| !blank(Some(v))) {
                self.check_window(rel, &format!("{name}.usage_window"), window);
            }
            if !blank(field(entry, "usage_count")) && blank(shared_window) && blank(field(entry, "usage_window")) {
                self.warn(rel, 1, "W109", format!("{name}.usage_count needs a usage_window that gives its period (section 5.1)"));
            }
            if let Some(resource @ Yaml::String(text)) = field(entry, "resource") {
                if !text.chars().any(char::is_whitespace) {
                    self.check_path_field(rel, &format!("{name}.resource"), resource);
                }
            }
        }
        ids
    }

    fn check_window(&mut self, rel: &str, name: &str, window: &Yaml) {
        if !matches!(window, Yaml::Hash(_)) || blank(field(window, "from")) || blank(field(window, "to")) {
            self.warn(rel, 1, "W101", format!("{name} is a {{ from, to }} mapping of timestamps (section 5.1)"));
            return;
        }
        for end in ["from", "to"] {
            let value = field(window, end).expect("checked above");
            self.check_timestamp(rel, &format!("{name}.{end}"), value);
        }
    }

    fn check_stale_after(&mut self, rel: &str, meta: &Yaml) {
        let Some(value) = field(meta, "stale_after").filter(|v| !blank(Some(v))) else { return };
        match parse_timestamp(value) {
            None => {
                let message = format!(
                    "stale_after does not parse, so consumers never treat the concept as fresh (section 5.5); found {}",
                    repr(value)
                );
                self.warn(rel, 1, "W101", message);
            }
            Some(moment) if self.now >= moment => {
                let message = format!("the concept is stale: stale_after {} has passed (section 5.5)", py_str(value));
                self.info(rel, 1, "I201", message);
            }
            Some(_) => {}
        }
    }

    fn check_body(&mut self, rel: &str, body: &str, body_line: usize, source_ids: &HashSet<String>) {
        let mut reported = HashSet::new();
        for (offset, line) in prose_lines(body) {
            let number = body_line + offset;
            for label in footnote_labels(&line) {
                if !source_ids.contains(&label) && reported.insert(label.clone()) {
                    self.warn(rel, number, "W108", format!("footnote [^{label}] has no sources entry with that id (section 5.1)"));
                }
            }
            for target in link_targets(&line) {
                if target.starts_with('#') {
                    continue;
                }
                match self.resolve(rel, &target, false) {
                    Target::Missing => {
                        self.warn(rel, number, "W115", format!("link target '{target}' is not in the bundle (section 6.1)"))
                    }
                    Target::Outside => self.warn(
                        rel,
                        number,
                        "W115",
                        format!("link target '{target}' points outside the bundle, so readers of the bundle cannot follow it (section 6.1)"),
                    ),
                    _ => {}
                }
            }
            for wikilink in wikilinks(&line) {
                self.warn(rel, number, "W900", format!("[[{wikilink}]] is not a link in OKF; convert it to [text](path)"));
            }
        }
    }

    fn check_actor(&mut self, rel: &str, name: &str, value: Option<&Yaml>) {
        if !matches!(value, Some(Yaml::String(s)) if is_actor(s)) {
            let found = value.map(repr).unwrap_or_else(|| "None".to_string());
            let message = format!(
                "{name} is an actor: <producer>/<version> or <scheme>:<id>, such as human:<id> (section 7); found {found}"
            );
            self.warn(rel, 1, "W103", message);
        }
    }

    fn check_timestamp(&mut self, rel: &str, name: &str, value: &Yaml) -> Option<i64> {
        let moment = parse_timestamp(value);
        if moment.is_none() {
            let message = format!(
                "{name} is an RFC 3339 date-time with an offset, such as 2026-06-30T14:00:00Z, or a date such as \
                 2026-06-30 (section 5); found {}",
                repr(value)
            );
            self.warn(rel, 1, "W101", message);
        }
        moment
    }

    fn check_path_field(&mut self, rel: &str, name: &str, value: &Yaml) {
        let Yaml::String(value) = value else { return };
        match self.resolve(rel, value, true) {
            Target::Missing => {
                self.warn(rel, 1, "W116", format!("{name} '{value}' does not resolve to a file in the bundle (section 6.2)"))
            }
            Target::Fallback => self.warn(
                rel,
                1,
                "W119",
                format!("{name} '{value}' resolves only from the bundle root, through the v0.2 fallback; write it as /{value} (section 6.2)"),
            ),
            _ => {}
        }
    }

    /// Resolve a link target or path field from the file `rel` with the §6 rules. A URL is external; so is a path
    /// field that climbs out of the bundle, while a body link that does is reported (validate.py lets it pass).
    fn resolve(&self, rel: &str, target: &str, path_field: bool) -> Target {
        if has_scheme(target) || target.starts_with("//") {
            return Target::External;
        }
        let bare = target.split('#').next().unwrap_or("");
        let clean = percent_decode(bare.split('?').next().unwrap_or(""));
        if clean.is_empty() {
            return Target::Found;
        }
        let base: Vec<&str> = if clean.starts_with('/') {
            Vec::new()
        } else {
            let mut parts: Vec<&str> = rel.split('/').collect();
            parts.pop();
            parts
        };
        let Some(candidate) = normalize(base, &clean) else {
            return if path_field { Target::External } else { Target::Outside };
        };
        if abs(&self.dir, &candidate).exists() {
            return Target::Found;
        }
        if path_field && self.root_fallback && !clean.starts_with('/') {
            if let Some(alternative) = normalize(Vec::new(), &clean) {
                if abs(&self.dir, &alternative).exists() {
                    return Target::Fallback;
                }
            }
        }
        Target::Missing
    }
}

/// `path` from the folder `base`, with `.` and `..` worked out; `None` when it climbs above the bundle.
fn normalize<'a>(mut base: Vec<&'a str>, path: &'a str) -> Option<String> {
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                base.pop()?;
            }
            part => base.push(part),
        }
    }
    Some(base.join("/"))
}

// ---- frontmatter ----------------------------------------------------------------------------------------------------

/// A file's frontmatter as validate.py reads it: the first line is exactly `---` and the block ends at the next.
enum Front {
    Absent,
    Unclosed,
    Duplicate { line: usize, key: String },
    Invalid(String),
    NotMapping,
    Ok { meta: Yaml, body: String, body_line: usize },
}

/// `text` has LF line endings and no BOM.
fn split_front(text: &str) -> Front {
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.first().map(|l| l.trim_end_matches('\r')) != Some("---") {
        return Front::Absent;
    }
    let Some(close) = lines.iter().skip(1).position(|l| l.trim_end_matches('\r') == "---").map(|i| i + 1) else {
        return Front::Unclosed;
    };
    let block = &lines[1..close];
    // The YAML parser stops at the first duplicate without saying which key; the lines say.
    if let Some((line, key)) = repeated_key(block) {
        return Front::Duplicate { line, key };
    }
    match parse_block(&block.join("\n")) {
        Ok(meta) => Front::Ok { meta, body: lines[close + 1..].join("\n"), body_line: close + 2 },
        Err(Some((line, info))) if info.contains("duplicate") => Front::Duplicate { line, key: String::new() },
        Err(Some((_, info))) => Front::Invalid(info),
        Err(None) => Front::NotMapping,
    }
}

/// The block as a YAML mapping (an empty block is an empty one). `Err(None)` when it parses but is not a mapping;
/// otherwise the line in the file and the parser's words.
fn parse_block(block: &str) -> Result<Yaml, Option<(usize, String)>> {
    match YamlLoader::load_from_str(block) {
        // The parser counts lines from 1 within the block, which starts on the file's second line.
        Err(e) => Err(Some((e.marker().line() + 1, e.info().to_string()))),
        Ok(docs) => match docs.into_iter().next() {
            None | Some(Yaml::Null) => Ok(Yaml::Hash(Default::default())),
            Some(meta @ Yaml::Hash(_)) => Ok(meta),
            Some(_) => Err(None),
        },
    }
}

/// The file line of the first top-level key that comes twice, and the key.
fn repeated_key(block: &[&str]) -> Option<(usize, String)> {
    let mut seen = HashSet::new();
    for (i, line) in block.iter().enumerate() {
        if let Some(key) = top_key(line) {
            if !seen.insert(key.clone()) {
                return Some((i + 2, key));
            }
        }
    }
    None
}

fn top_key(line: &str) -> Option<String> {
    let first = line.chars().next()?;
    if first.is_whitespace() || matches!(first, '#' | '-' | '[' | ']' | '{' | '}' | ',' | '?' | '|' | '>' | '&' | '*' | '!' | '%' | '@' | '`') {
        return None;
    }
    let (key, rest) = if first == '"' || first == '\'' {
        let close = line[1..].find(first)? + 1;
        (&line[1..close], line[close + 1..].trim_start_matches([' ', '\t']))
    } else {
        let colon = line.char_indices().find(|&(i, c)| {
            c == ':' && line[i + 1..].chars().next().is_none_or(|n| n == ' ' || n == '\t')
        })?;
        (line[..colon.0].trim_end(), &line[colon.0..])
    };
    rest.starts_with(':').then(|| key.to_string())
}

/// The byte ranges of a frontmatter block as render.py reads one: block start, block end, body start.
fn front_span(text: &str) -> Option<(usize, usize, usize)> {
    let mut offset = 0;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        match start {
            None if bare != "---" => return None,
            None => start = Some(offset + line.len()),
            Some(start) if bare == "---" => return Some((start, offset, offset + line.len())),
            Some(_) => {}
        }
        offset += line.len();
    }
    None
}

fn starts_with_front(text: &str) -> bool {
    text.split('\n').next().is_some_and(|l| l.trim_end_matches('\r') == "---")
}

// ---- YAML values, read the way validate.py's Python sees them -------------------------------------------------------

/// A key's value; YAML null counts as absent, as `dict.get` answers `None` for both.
fn field<'a>(meta: &'a Yaml, key: &str) -> Option<&'a Yaml> {
    match &meta[key] {
        Yaml::BadValue | Yaml::Null => None,
        value => Some(value),
    }
}

/// §11.2: null, an empty string and an empty list mean an absent key.
fn blank(value: Option<&Yaml>) -> bool {
    match value {
        None | Some(Yaml::Null) => true,
        Some(Yaml::String(s)) => s.is_empty(),
        Some(Yaml::Array(items)) => items.is_empty(),
        Some(_) => false,
    }
}

/// §11.2: one item stands for a list with one item.
fn as_list(value: Option<&Yaml>) -> Vec<&Yaml> {
    match value {
        _ if blank(value) => Vec::new(),
        Some(Yaml::Array(items)) => items.iter().collect(),
        Some(other) => vec![other],
        None => Vec::new(),
    }
}

fn py_str(value: &Yaml) -> String {
    match value {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => if *b { "True" } else { "False" }.to_string(),
        Yaml::Array(items) => format!("[{}]", items.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Yaml::Hash(map) => {
            let pairs: Vec<String> = map.iter().map(|(k, v)| format!("{}: {}", repr(k), repr(v))).collect();
            format!("{{{}}}", pairs.join(", "))
        }
        _ => "None".to_string(),
    }
}

fn repr(value: &Yaml) -> String {
    match value {
        Yaml::String(s) => format!("'{s}'"),
        other => py_str(other),
    }
}

fn type_name(value: &Yaml) -> &'static str {
    match value {
        Yaml::Integer(_) => "int",
        Yaml::Real(_) => "float",
        Yaml::Boolean(_) => "bool",
        Yaml::Array(_) => "list",
        Yaml::Hash(_) => "dict",
        Yaml::String(_) => "str",
        _ => "NoneType",
    }
}

/// `str(value)` when Python counts it as true, as render.py's `fm.get(key) or default` does.
fn truthy_text(value: Option<&Yaml>) -> Option<String> {
    let truthy = match value? {
        Yaml::String(s) => !s.is_empty(),
        Yaml::Integer(i) => *i != 0,
        Yaml::Real(s) => !matches!(s.parse::<f64>(), Ok(f) if f == 0.0),
        Yaml::Boolean(b) => *b,
        Yaml::Array(items) => !items.is_empty(),
        Yaml::Hash(map) => !map.is_empty(),
        _ => false,
    };
    truthy.then(|| py_str(value.expect("checked above")))
}

fn scalar(value: &Yaml) -> Option<String> {
    match value {
        Yaml::String(_) | Yaml::Real(_) | Yaml::Integer(_) | Yaml::Boolean(_) => {
            Some(py_str(value).trim().to_string()).filter(|s| !s.is_empty())
        }
        _ => None,
    }
}

fn version_tuple(text: &str) -> Option<Vec<i64>> {
    text.split('.').map(|part| part.trim().parse().ok()).collect()
}

// ---- value shapes ---------------------------------------------------------------------------------------------------

fn digits(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(u8::is_ascii_digit)
}

fn is_date(b: &[u8]) -> bool {
    b.len() == 10 && digits(&b[0..4]) && b[4] == b'-' && digits(&b[5..7]) && b[7] == b'-' && digits(&b[8..10])
}

fn is_datetime(b: &[u8]) -> bool {
    if b.len() < 20
        || !is_date(&b[..10])
        || !matches!(b[10], b'T' | b't')
        || !digits(&b[11..13])
        || b[13] != b':'
        || !digits(&b[14..16])
        || b[16] != b':'
        || !digits(&b[17..19])
    {
        return false;
    }
    let mut zone = &b[19..];
    if zone.first() == Some(&b'.') {
        let n = zone[1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 {
            return false;
        }
        zone = &zone[1 + n..];
    }
    matches!(zone, [b'Z' | b'z'])
        || (zone.len() == 6 && matches!(zone[0], b'+' | b'-') && digits(&zone[1..3]) && zone[3] == b':' && digits(&zone[4..6]))
}

/// Seconds since 1970 for the two RFC 3339 forms §5 allows; anything else is `None`.
fn parse_timestamp(value: &Yaml) -> Option<i64> {
    let Yaml::String(text) = value else { return None };
    (is_date(text.as_bytes()) || is_datetime(text.as_bytes())).then(|| parse_time(text)).flatten()
}

/// `<producer>/<version>` or `<scheme>:<id>` (§7).
fn is_actor(text: &str) -> bool {
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return false;
    }
    let tool = text.split_once('/').is_some_and(|(p, rest)| !p.is_empty() && !p.contains(':') && !rest.is_empty());
    let scheme = text.split_once(':').is_some_and(|(scheme, rest)| {
        let mut chars = scheme.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
            && !rest.is_empty()
    });
    tool || scheme
}

fn is_spdx(text: &str) -> bool {
    let parts: Vec<&str> = text.split(' ').collect();
    parts.len() % 2 == 1
        && parts.iter().enumerate().all(|(i, part)| {
            if i % 2 == 1 {
                matches!(*part, "AND" | "OR" | "WITH")
            } else {
                !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-'))
            }
        })
}

fn has_scheme(text: &str) -> bool {
    let mut chars = text.chars();
    if !chars.next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return false;
    }
    for c in chars {
        if c == ':' {
            return true;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
            return false;
        }
    }
    false
}

fn is_date_heading(line: &str) -> bool {
    line.strip_prefix("## ").is_some_and(|rest| {
        rest.len() >= 10 && is_date(&rest.as_bytes()[..10]) && rest.get(10..).is_some_and(|tail| tail.trim().is_empty())
    })
}

// ---- body -----------------------------------------------------------------------------------------------------------

/// Body lines outside fenced and indented code, with inline code removed, and their offset in the body.
fn prose_lines(body: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut fence: Option<&str> = None;
    for (offset, line) in body.split('\n').enumerate() {
        let stripped = line.trim_start();
        match fence {
            None if stripped.starts_with("```") || stripped.starts_with("~~~") => {
                fence = Some(if stripped.starts_with("```") { "```" } else { "~~~" });
                continue;
            }
            Some(open) => {
                if stripped.starts_with(open) {
                    fence = None;
                }
                continue;
            }
            None => {}
        }
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        out.push((offset, without_inline_code(line)));
    }
    out
}

fn without_inline_code(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('`') {
        let Some(len) = rest[open + 1..].find('`') else { break };
        out.push_str(&rest[..open]);
        rest = &rest[open + 1 + len + 1..];
    }
    out.push_str(rest);
    out
}

fn footnote_labels(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("[^") {
        let after = &rest[at + 2..];
        match after.find(|c: char| c == ']' || c.is_whitespace()) {
            Some(end) if end > 0 && after[end..].starts_with(']') => {
                out.push(after[..end].to_string());
                rest = &after[end + 1..];
            }
            _ => rest = &rest[at + 1..],
        }
    }
    out
}

/// The targets of `[text](target)` links, not images, as validate.py's pattern finds them.
fn link_targets(line: &str) -> Vec<String> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' && (i == 0 || bytes[i - 1] != b'!') {
            if let Some((target, end)) = link_at(line, i) {
                out.push(target);
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out
}

fn link_at(line: &str, start: usize) -> Option<(String, usize)> {
    let b = line.as_bytes();
    let space = |i: usize| b.get(i).is_some_and(u8::is_ascii_whitespace);
    let mut i = start + 1 + line[start + 1..].find(']')? + 1;
    if b.get(i) != Some(&b'(') {
        return None;
    }
    i += 1;
    while space(i) {
        i += 1;
    }
    if b.get(i) == Some(&b'<') {
        i += 1;
    }
    let from = i;
    while b.get(i).is_some_and(|&c| c != b')' && c != b'>' && !c.is_ascii_whitespace()) {
        i += 1;
    }
    if i == from {
        return None;
    }
    let target = line[from..i].to_string();
    if b.get(i) == Some(&b'>') {
        i += 1;
    }
    let mut j = i;
    while space(j) {
        j += 1;
    }
    if j > i && b.get(j) == Some(&b'"') {
        if let Some(len) = line[j + 1..].find('"') {
            i = j + 1 + len + 1;
        }
    }
    while space(i) {
        i += 1;
    }
    (b.get(i) == Some(&b')')).then_some((target, i + 1))
}

fn wikilinks(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("[[") {
        let Some(len) = rest[start + 2..].find("]]") else { break };
        out.push(rest[start + 2..start + 2 + len].to_string());
        rest = &rest[start + 4 + len..];
    }
    out
}

fn percent_decode(text: &str) -> String {
    let b = text.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A path as render.py links it: percent-encoded except letters, digits and `/._-~`.
fn link_path(rel: &str) -> String {
    let mut out = String::new();
    for &byte in rel.as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/._-~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Python's `str.title()`: a letter after a letter is lower case, any other letter upper case.
fn title_case(text: &str) -> String {
    let mut out = String::new();
    let mut after_letter = false;
    for c in text.chars() {
        if c.is_alphabetic() {
            if after_letter {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            after_letter = true;
        } else {
            out.push(c);
            after_letter = false;
        }
    }
    out
}

// ---- files ----------------------------------------------------------------------------------------------------------

/// A vault-relative path with `/`, without empty or `.` segments. `..` is refused: nothing here leaves the vault.
fn clean_rel(rel: &str) -> Result<String, String> {
    let rel = rel.trim().replace('\\', "/");
    let parts: Vec<&str> = rel.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    if parts.contains(&"..") {
        return Err(format!("\"{rel}\" climbs out of its folder with \"..\"; give a path inside the vault."));
    }
    Ok(parts.join("/"))
}

fn one_line(text: &str, name: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(format!("The bundle needs a {name}."));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("The bundle's {name} must be one line of text."));
    }
    Ok(text.to_string())
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

fn abs(base: &Path, rel: &str) -> PathBuf {
    rel.split('/').filter(|s| !s.is_empty()).fold(base.to_path_buf(), |path, part| path.join(part))
}

fn rel_of(base: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(base).ok()?;
    let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    Some(parts.join("/"))
}

fn hidden(entry: &DirEntry) -> bool {
    entry.file_name().to_string_lossy().starts_with('.')
}

fn read_text(path: &Path) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    std::fs::read(path).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn split_bom(text: &str) -> (&'static str, &str) {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    }
}

fn normalized(text: &str) -> String {
    split_bom(text).1.replace("\r\n", "\n")
}

/// A file written with CRLF keeps CRLF.
fn newline_of(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

fn write(root: &Path, rel: &str, text: &str) -> Result<(), String> {
    write_note(root, rel, text.as_bytes()).map_err(|e| format!("Could not write {rel}: {e}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const TODAY: &str = "2026-12-15";
    const NOW_MS: i64 = 1_797_292_800_000; // 2026-12-15T00:00:00Z

    fn new(folder: &str) -> NewBundle {
        NewBundle {
            folder: folder.to_string(),
            title: "Team knowledge".to_string(),
            description: "What the team knows: \"facts\" and how-tos.".to_string(),
            license: None,
        }
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let path = abs(root, rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn get(root: &Path, rel: &str) -> String {
        fs::read_to_string(abs(root, rel)).unwrap()
    }

    fn concept(kind: &str, title: &str, description: &str, body: &str) -> String {
        format!(
            "---\ntype: {kind}\ntitle: \"{title}\"\ndescription: \"{description}\"\n\
             generated: {{ by: \"jott/test\", at: \"2026-12-01T10:00:00Z\" }}\n---\n\n{body}\n"
        )
    }

    fn codes(report: &Report) -> Vec<&str> {
        report.findings.iter().map(|f| f.code.as_str()).collect()
    }

    #[test]
    fn init_refuses_the_vault_root_dot_folders_and_climbing_out() {
        let dir = tempfile::tempdir().unwrap();
        let err = init_bundle(dir.path(), &new(" / "), TODAY).unwrap_err();
        assert!(err.contains("INDEX.md") && err.contains("knowledge"), "{err}");
        assert!(init_bundle(dir.path(), &new(".hidden/kb"), TODAY).is_err());
        assert!(init_bundle(dir.path(), &new("../kb"), TODAY).is_err());
        let mut untitled = new("kb");
        untitled.title = "  ".to_string();
        assert!(init_bundle(dir.path(), &untitled, TODAY).unwrap_err().contains("title"));
        assert!(!dir.path().join("index.md").exists() && !dir.path().join("kb").exists());
    }

    #[test]
    fn init_creates_index_and_log_and_refuses_twice_and_inside() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = init_bundle(dir.path(), &new("/knowledge/"), TODAY).unwrap();
        assert_eq!(bundle.rel, "knowledge");
        assert_eq!(bundle.okf_version.as_deref(), Some("0.3"));
        assert_eq!(bundle.description.as_deref(), Some("What the team knows: \"facts\" and how-tos."));
        assert_eq!(
            get(dir.path(), "knowledge/index.md"),
            format!(
                "---\nokf_version: \"0.3\"\ntitle: \"Team knowledge\"\n\
                 description: \"What the team knows: \\\"facts\\\" and how-tos.\"\n---\n\n# Team knowledge\n\n{INDEX_MARKER}\n"
            )
        );
        assert_eq!(
            get(dir.path(), "knowledge/log.md"),
            "# Bundle history\n\n## 2026-12-15\n\n* **Creation**: Bundle created with Jott.\n"
        );
        assert!(init_bundle(dir.path(), &new("knowledge"), TODAY).unwrap_err().contains("already a bundle"));
        assert!(init_bundle(dir.path(), &new("knowledge/sub"), TODAY).unwrap_err().contains("\"knowledge\""));
        assert_eq!(find_bundles(dir.path()), vec![bundle]);
    }

    #[test]
    fn init_prepends_frontmatter_to_a_handwritten_index_and_refuses_a_concept_there() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "kb/index.md", "# My own map\r\n\r\nSee [a](a.md).\r\n");
        put(dir.path(), "kb/log.md", "# Bundle history\n\n## 2026-12-01\n\n* older\n");
        init_bundle(dir.path(), &new("kb"), TODAY).unwrap();
        let index = get(dir.path(), "kb/index.md");
        assert!(index.starts_with("---\r\nokf_version: \"0.3\"\r\n"), "{index}");
        assert!(index.ends_with("---\r\n\r\n# My own map\r\n\r\nSee [a](a.md).\r\n"), "{index}");
        assert!(get(dir.path(), "kb/log.md").starts_with("# Bundle history\n\n## 2026-12-15\n\n* **Creation**"));
        assert_eq!(refresh_indexes(dir.path(), "kb").unwrap(), Vec::<String>::new(), "the hand-written body stays");

        put(dir.path(), "other/index.md", "---\ntype: Idea\n---\nBody\n");
        assert!(init_bundle(dir.path(), &new("other"), TODAY).unwrap_err().contains("reserved"));
    }

    #[test]
    fn refresh_lists_concepts_keeps_handwritten_sub_indexes_and_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_bundle(root, &new("kb"), TODAY).unwrap();
        put(root, "kb/tables/My Orders.md", &concept("Table", "Orders", "One row per order.", "Body"));
        put(root, "kb/tables/customers.md", &concept("Table", "customers", "", "Body").replace("type: Table", "type: Table\nstatus: draft"));
        put(root, "kb/metrics/index.md", "# Hand-made\n");
        put(root, "kb/metrics/revenue.md", &concept("Metric", "Revenue", "Money in.", "Body"));
        put(root, "kb/.okf-staging/x.md", &concept("Table", "Hidden", "", ""));
        let written = refresh_indexes(root, "kb").unwrap();
        assert_eq!(written, vec!["kb/index.md", "kb/tables/index.md"]);
        let index = get(root, "kb/index.md");
        assert!(
            index.ends_with(&format!(
                "# Team knowledge\n\n{INDEX_MARKER}\n\n# Directories\n\n\
                 * [Metrics](metrics/index.md) - 1 concept: Metric\n\
                 * [Tables](tables/index.md) - 2 concepts: Table\n"
            )),
            "{index}"
        );
        assert_eq!(
            get(root, "kb/tables/index.md"),
            format!(
                "{INDEX_MARKER}\n\n# Table\n\n* [customers](customers.md) (draft)\n\
                 * [Orders](My%20Orders.md) - One row per order.\n"
            )
        );
        assert_eq!(get(root, "kb/metrics/index.md"), "# Hand-made\n");
        assert!(refresh_indexes(root, "kb").unwrap().is_empty());
        assert!(refresh_indexes(root, "").is_err());
    }

    #[test]
    fn refresh_adds_a_missing_version_first_and_keeps_the_other_lines() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "kb/index.md", "---\n# mine\ntitle:   Kept  \n---\n\n# Old\n\n<!-- okf-convert:generated-index -->\n");
        assert_eq!(refresh_indexes(dir.path(), "kb").unwrap(), vec!["kb/index.md"]);
        assert_eq!(
            get(dir.path(), "kb/index.md"),
            format!("---\nokf_version: \"0.3\"\n# mine\ntitle:   Kept  \n---\n\n# Kept\n\n{INDEX_MARKER}\n")
        );
    }

    #[test]
    fn append_log_puts_new_days_first_and_merges_the_same_day() {
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "kb/log.md", "# Bundle history\n\n```\n## 2030-01-01\n```\n\n## 2026-12-01\n\n* old\n");
        append_log(dir.path(), "kb", TODAY, &["first".to_string()]).unwrap();
        append_log(dir.path(), "kb", TODAY, &["* second".to_string()]).unwrap();
        assert_eq!(
            get(dir.path(), "kb/log.md"),
            "# Bundle history\n\n```\n## 2030-01-01\n```\n\n## 2026-12-15\n\n* second\n* first\n\n## 2026-12-01\n\n* old\n"
        );
    }

    #[test]
    fn a_clean_bundle_checks_clean() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_bundle(root, &new("kb"), TODAY).unwrap();
        let body = "Joins [customers](customers.md) and [x](/tables/orders.md#top), [web](https://x.org), [me](mailto:a@b).\
                    \n\nBooked as revenue.[^policy]\n\n[^policy]: The policy\n\n```\n[[code]] [b](nowhere.md)\n```";
        let text = concept("Table", "Orders", "One row per order.", body)
            .replace("---\n\n", "sources:\n  - id: policy\n    resource: https://example.org/policy\n---\n\n");
        put(root, "kb/tables/orders.md", &text);
        put(root, "kb/tables/customers.md", &concept("Table", "Customers", "People who buy.", "Body"));
        refresh_indexes(root, "kb").unwrap();
        let report = check_bundle(root, "kb", NOW_MS).unwrap();
        assert_eq!((report.errors, report.warnings, report.info), (0, 0, 0), "{:#?}", report.findings);
        assert_eq!((report.concepts, report.files_checked), (2, 5), "index, log, tables/index and two concepts");
        assert_eq!(report.okf_version.as_deref(), Some("0.3"));
    }

    #[test]
    fn check_reports_what_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        put(root, "kb/plain.md", "Just a note\n");
        put(root, "kb/broken.md", &concept("Idea", "Broken", "x", "See [gone](gone.md) and [up](../../out.md).\n\nA claim.[^nope] [[Wiki]]"));
        put(root, "kb/twice.md", "---\ntype: Idea\ntitle: a\ntype: Person\n---\n");
        put(root, "kb/sub/index.md", "---\ntitle: x\n---\n");
        put(root, "kb/log.md", "---\nx: 1\n---\n## yesterday\n## 2026-01-01\n## 2026-02-01\n");
        let report = check_bundle(root, "kb", NOW_MS).unwrap();
        let found = codes(&report);
        for code in ["W125", "W120", "W115", "W108", "W900", "E007", "E004", "E006", "E005", "W118"] {
            assert!(found.contains(&code), "{code} missing from {found:?}");
        }
        assert_eq!(found.iter().filter(|c| **c == "W115").count(), 2, "{:#?}", report.findings);
        let dup = report.findings.iter().find(|f| f.code == "E007").unwrap();
        assert_eq!((dup.path.as_str(), dup.line), ("kb/twice.md", 4));
        let wiki = report.findings.iter().find(|f| f.code == "W900").unwrap();
        assert_eq!((wiki.path.as_str(), wiki.line), ("kb/broken.md", 10));
        assert_eq!(report.concepts, 1);
    }

    #[test]
    fn check_reports_field_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_bundle(root, &new("kb"), TODAY).unwrap();
        put(
            root,
            "kb/a.md",
            "---\ntype: Idea\ntags: a, b\nstatus: done\nsuperseded_by: /a.md\nstale_after: \"2026-01-01\"\nowner: me\n\
             generated: { by: \"no actor\", at: \"2026-12-01\" }\nverified: [{ by: \"human:x\", at: \"2026-11-01T00:00:00Z\" }, { by: x }]\n\
             sources:\n  - id: s\n    resource: https://x\n  - id: s\n    resource: https://y\n  - title: t\n---\nBody\n",
        );
        let found = codes(&check_bundle(root, "kb", NOW_MS).unwrap()).join(" ");
        for code in ["W110", "W105", "W123", "W103", "W122", "W104", "I204", "W107", "W106", "I201", "I203"] {
            assert!(found.contains(code), "{code} missing from {found}");
        }
    }

    #[test]
    fn bundles_are_found_and_the_innermost_one_answers_for_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_bundle(root, &new("work/kb"), TODAY).unwrap();
        put(root, "work/kb/inner/index.md", "---\nokf_version: \"0.3\"\ntitle: Inner\n---\n");
        put(root, ".trash/index.md", "---\nokf_version: \"0.3\"\n---\n");
        let rels: Vec<String> = find_bundles(root).into_iter().map(|b| b.rel).collect();
        assert_eq!(rels, ["work/kb", "work/kb/inner"]);
        assert_eq!(bundle_for(root, "work/kb/inner/deep/x.md").unwrap().title.as_deref(), Some("Inner"));
        assert_eq!(bundle_for(root, "work/kb/x.md").unwrap().rel, "work/kb");
        assert!(bundle_for(root, "work/x.md").is_none());
        assert!(bundle_for(root, "work/kb/.okf-staging/x.md").is_none());
        // The outer bundle neither checks nor lists the inner one's files.
        put(root, "work/kb/inner/plain.md", "no frontmatter\n");
        assert!(!codes(&check_bundle(root, "work/kb", NOW_MS).unwrap()).contains(&"W120"));
    }
}
