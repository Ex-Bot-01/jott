//! The OKF fields of the note on screen, read and changed one key at a time.
//!
//! A note stays plain markdown until the person makes it an OKF concept; the only metadata Jott writes is OKF v0.3
//! frontmatter. Edits here change the lines of the keys they name and nothing else (§4: "a producer that modifies an
//! existing file SHOULD NOT re-serialize values that it did not change"), keep every key Jott does not know (§4.1),
//! never touch the body, and keep the note's line endings. Each function answers the new text; the window puts it into
//! the editor, so the save, the undo history and the conflict check all work as for typing.

use super::okf::{blocks_of, check, front_matter as any_front_matter, opens_yaml, standard_links, yaml_escape, Block, Check, Within};
use yaml_rust2::{Yaml, YamlLoader};

/// The note's frontmatter, by the rule the renderer and the editor share: closed, and opening with a YAML key or
/// comment. A note that starts with a horizontal rule has none.
fn front_matter(text: &str) -> Option<(Vec<String>, String)> {
    any_front_matter(text).filter(|(front, _)| front.first().is_some_and(|line| opens_yaml(line)))
}

/// The keys the panel edits. Anything else in the frontmatter is shown as it is and kept.
pub const EDITABLE: [&str; 7] = ["type", "title", "description", "tags", "status", "resource", "stale_after"];

/// Who did something to the content, and when (§5.2).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Event {
    pub by: String,
    pub at: String,
}

/// One verification event in `verified`, with whether it is current against `generated.at` (§5.2–5.3).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct VerifiedEvent {
    pub by: String,
    pub at: String,
    /// True when `at >= generated.at`, or when no `generated` is recorded; false when older (history).
    pub current: bool,
}

/// One source entry in the concept's `sources` list (§5.1), so the panel can open an archived original or URL.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    pub id: Option<String>,
    pub title: Option<String>,
    pub resource: String,
}

/// What the frontmatter says, read the way an OKF consumer reads it (§11.2): null, empty text and an empty list count
/// as absent, and a single value where a list belongs counts as a list of one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fields {
    /// The note starts with a closed frontmatter block.
    pub frontmatter: bool,
    /// It has a non-empty `type`, which is what makes a note an OKF concept (§3.2).
    pub concept: bool,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub status: Option<String>,
    pub resource: Option<String>,
    pub stale_after: Option<String>,
    pub sources: Vec<SourceRef>,
    pub generated: Option<Event>,
    pub verified: Vec<VerifiedEvent>,
    /// `unverified`, `machine-confirmed` or `human-reviewed`, from the current verifications only (§5.3).
    pub tier: &'static str,
    /// A person reviewed it, but before the last change to the content.
    pub reviewed_before_change: bool,
    /// `stale_after` has passed, or cannot be read — which a consumer must not treat as fresh (§11.2).
    pub stale: bool,
    /// Keys the panel does not edit, in file order, so the window can say they are there and kept.
    pub other_keys: Vec<String>,
    pub check: Check,
}

/// One change from the panel: a key and its new value, or `None` to remove it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct FieldEdit {
    pub key: String,
    pub value: Option<FieldValue>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(untagged)]
pub enum FieldValue {
    Text(String),
    List(Vec<String>),
}

/// Read the fields. `now_ms` decides staleness.
pub fn fields(text: &str, now_ms: i64) -> Fields {
    let text = text.replace("\r\n", "\n");
    let mut out = Fields {
        frontmatter: false,
        concept: false,
        kind: None,
        title: None,
        description: None,
        tags: Vec::new(),
        status: None,
        resource: None,
        stale_after: None,
        sources: Vec::new(),
        generated: None,
        verified: Vec::new(),
        tier: "unverified",
        reviewed_before_change: false,
        stale: false,
        other_keys: Vec::new(),
        check: Check::default(),
    };
    let Some((front, _)) = front_matter(&text) else { return out };
    out.frontmatter = true;
    out.check = check(&text);
    out.other_keys = blocks_of(&front)
        .into_iter()
        .map(|b| b.key)
        .filter(|k| !k.is_empty() && !EDITABLE.contains(&k.as_str()) && k != "generated" && k != "verified")
        .collect();

    let Ok(docs) = YamlLoader::load_from_str(&front.join("\n")) else { return out };
    let Some(Yaml::Hash(map)) = docs.into_iter().next() else { return out };
    let get = |key: &str| map.get(&Yaml::String(key.to_string()));

    out.kind = get("type").and_then(scalar);
    out.concept = out.kind.is_some();
    out.title = get("title").and_then(scalar);
    out.description = get("description").and_then(scalar);
    out.status = get("status").and_then(scalar);
    out.resource = get("resource").and_then(scalar);
    out.stale_after = get("stale_after").and_then(scalar);
    out.tags = match get("tags") {
        Some(Yaml::Array(items)) => items.iter().filter_map(scalar).collect(),
        Some(other) => scalar(other).into_iter().collect(),
        None => Vec::new(),
    };
    out.sources = match get("sources") {
        Some(Yaml::Array(items)) => items.iter().filter_map(source_ref).collect(),
        Some(other) => source_ref(other).into_iter().collect(),
        None => Vec::new(),
    };
    out.generated = get("generated").and_then(event);
    let raw_verified: Vec<Event> = match get("verified") {
        Some(Yaml::Array(items)) => items.iter().filter_map(event).collect(),
        Some(other) => event(other).into_iter().collect(),
        None => Vec::new(),
    };

    // A verification is current when it is at or after the last meaningful change, or when nothing records one (§5.3).
    // A time that cannot be read cannot be shown to be current.
    let changed = out.generated.as_ref().map(|g| parse_time(&g.at));
    let is_current = |e: &Event| match (&changed, parse_time(&e.at)) {
        (None, _) => true,
        (Some(Some(changed)), Some(at)) => at >= *changed,
        _ => false,
    };
    out.verified = raw_verified
        .into_iter()
        .map(|e| {
            let current = is_current(&e);
            VerifiedEvent { by: e.by, at: e.at, current }
        })
        .collect();
    let human = |e: &VerifiedEvent| e.by.starts_with("human:");
    out.tier = if out.verified.iter().any(|e| e.current && human(e)) {
        "human-reviewed"
    } else if out.verified.iter().any(|e| e.current) {
        "machine-confirmed"
    } else {
        "unverified"
    };
    out.reviewed_before_change = out.tier != "human-reviewed" && out.verified.iter().any(human);
    out.stale = match &out.stale_after {
        None => false,
        Some(when) => parse_time(when).is_none_or(|at| now_ms.div_euclid(1000) >= at),
    };
    out
}

/// Change the named keys and leave every other line as it was. Refused for a note without frontmatter (that is
/// [`make_concept`]'s job), for a key the panel does not edit, and for removing `type`.
pub fn set_fields(text: &str, edits: &[FieldEdit]) -> Result<String, String> {
    let crlf = text.contains("\r\n");
    let text = text.replace("\r\n", "\n");
    let Some((front, body)) = front_matter(&text) else {
        return Err("This note has no frontmatter yet. Make it an OKF concept first.".to_string());
    };
    let mut blocks = blocks_of(&front);
    for edit in edits {
        apply(&mut blocks, edit)?;
    }
    Ok(endings(assemble(&blocks, &body), crlf))
}

/// Make a plain note an OKF concept: frontmatter with the given keys (a non-empty `type` among them) goes on top, and
/// `generated` says the person wrote it when their id is known. When `verified` is true, their `verified` event is
/// also recorded with the same timestamp (never done unless explicitly asked, and requires an author name). The body
/// is not changed, except that `[[wikilinks]]` become standard links when the person asked for that (`links`): OKF
/// does not count a wikilink as a link. A note that already has frontmatter without a `type` gets the keys added to it.
pub fn make_concept(
    text: &str,
    edits: &[FieldEdit],
    author: Option<&str>,
    at: &str,
    links: Option<Within>,
    verified: bool,
) -> Result<String, String> {
    let author = match author.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => Some(person(a)?),
        None => None,
    };
    if verified && author.is_none() {
        return Err("Say who verified the note: OKF records the person as human:<name>.".to_string());
    }
    let crlf = text.contains("\r\n");
    let normal = text.replace("\r\n", "\n");
    let has_type = edits.iter().any(|e| e.key == "type" && matches!(&e.value, Some(FieldValue::Text(t)) if !t.trim().is_empty()));
    if !has_type {
        return Err("Give the concept a type, for example Meeting Notes.".to_string());
    }
    let (front, body) = match front_matter(&normal) {
        // A block that is not a YAML mapping is not frontmatter to add keys to: the note is plain, and keeps every
        // byte of it below the new block.
        Some((front, body)) if is_mapping(&front) => {
            if fields(&normal, 0).concept {
                return Err("This note is already an OKF concept.".to_string());
            }
            (front, body)
        }
        _ => (Vec::new(), if normal.is_empty() { String::new() } else { format!("\n{normal}") }),
    };
    let body = match links {
        Some(within) => standard_links(&body, within),
        None => body,
    };
    let mut blocks = blocks_of(&front);
    for edit in edits {
        apply(&mut blocks, edit)?;
    }
    if let Some(author) = &author {
        set_generated(&mut blocks, author, at);
    }
    let out = endings(assemble(&blocks, &body), crlf);
    if verified {
        super::okf::verify(&out, author.as_deref().expect("checked above"), at)
    } else {
        Ok(out)
    }
}

/// The person changed the content: record them in `generated`, so a review older than this change no longer counts as
/// current (§5.3). Offered by the window after an edit, never done on its own.
pub fn stamp_generated(text: &str, author: &str, at: &str) -> Result<String, String> {
    let author = person(author)?;
    let crlf = text.contains("\r\n");
    let normal = text.replace("\r\n", "\n");
    if !fields(&normal, 0).concept {
        return Err("Only an OKF concept records who changed it.".to_string());
    }
    let (front, body) = front_matter(&normal).expect("a concept has frontmatter");
    let mut blocks = blocks_of(&front);
    set_generated(&mut blocks, &author, at);
    Ok(endings(assemble(&blocks, &body), crlf))
}

/// The frontmatter lines parse as a YAML mapping — or as nothing at all, for a block holding only comments.
fn is_mapping(front: &[String]) -> bool {
    matches!(
        YamlLoader::load_from_str(&front.join("\n")).map(|docs| docs.into_iter().next()),
        Ok(Some(Yaml::Hash(_))) | Ok(None)
    )
}

fn person(name: &str) -> Result<String, String> {
    let name = name.trim();
    let name = name.strip_prefix("human:").unwrap_or(name).trim();
    if name.is_empty() {
        return Err("Say who you are: OKF records a person as human:<name>.".to_string());
    }
    if name.chars().any(char::is_control) || name.chars().count() > 100 {
        return Err("The name must be one line of at most 100 characters.".to_string());
    }
    Ok(name.to_string())
}

fn set_generated(blocks: &mut Vec<Block>, author: &str, at: &str) {
    let line = format!("generated: {{ by: \"human:{}\", at: \"{}\" }}", yaml_escape(author), yaml_escape(at));
    match blocks.iter().position(|b| b.key == "generated") {
        Some(i) => blocks[i] = replaced(&blocks[i], line),
        None => {
            let at = blocks.iter().position(|b| b.key == "verified").unwrap_or(blocks.len());
            blocks.insert(at, Block { key: "generated".to_string(), lines: vec![line] });
        }
    }
}

fn apply(blocks: &mut Vec<Block>, edit: &FieldEdit) -> Result<(), String> {
    let key = edit.key.as_str();
    if !EDITABLE.contains(&key) {
        return Err(format!("`{key}` is not a field Jott edits; change it in the text."));
    }
    let line = match &edit.value {
        Some(FieldValue::Text(t)) if !t.trim().is_empty() => Some(format!("{key}: {}", yaml_scalar(t.trim()))),
        Some(FieldValue::List(items)) => {
            let items: Vec<String> = items.iter().map(|i| i.trim()).filter(|i| !i.is_empty()).map(yaml_flow_item).collect();
            if items.is_empty() { None } else { Some(format!("{key}: [{}]", items.join(", "))) }
        }
        _ => None,
    };
    let found = blocks.iter().position(|b| b.key == key);
    match (line, found) {
        (Some(line), Some(i)) => blocks[i] = replaced(&blocks[i], line),
        (Some(line), None) => {
            // New keys go with the descriptive ones, ahead of provenance and trust.
            let at = blocks
                .iter()
                .position(|b| ["generated", "verified", "sources", "usage_window"].contains(&b.key.as_str()))
                .unwrap_or(blocks.len());
            blocks.insert(at, Block { key: key.to_string(), lines: vec![line] });
        }
        (None, _) if key == "type" => return Err("`type` is the one field OKF requires; it cannot be empty.".to_string()),
        (None, Some(i)) => {
            let kept: Vec<String> = blocks[i].lines.iter().skip(1).filter(|l| loose(l)).cloned().collect();
            if kept.is_empty() {
                blocks.remove(i);
            } else {
                blocks[i] = Block { key: String::new(), lines: kept };
            }
        }
        (None, None) => {}
    }
    Ok(())
}

/// A block with its value replaced by `line`, keeping the blank lines and comments that followed it.
fn replaced(block: &Block, line: String) -> Block {
    let mut lines = vec![line];
    lines.extend(block.lines.iter().skip(1).filter(|l| loose(l)).cloned());
    Block { key: block.key.clone(), lines }
}

/// A line that belongs to no value: blank, or a comment at the start of the line.
fn loose(line: &str) -> bool {
    line.trim().is_empty() || line.starts_with('#')
}

fn assemble(blocks: &[Block], body: &str) -> String {
    let mut out = String::from("---\n");
    for line in blocks.iter().flat_map(|b| &b.lines) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("---\n");
    out.push_str(body);
    out
}

fn endings(text: String, crlf: bool) -> String {
    if crlf { text.replace('\n', "\r\n") } else { text }
}

/// A YAML scalar written plain when that reads back as the same text, quoted otherwise.
fn yaml_scalar(text: &str) -> String {
    if needs_quotes(text) { format!("\"{}\"", escape(text)) } else { text.to_string() }
}

/// An item of a `[a, b]` list, where commas and brackets also need quotes.
fn yaml_flow_item(text: &str) -> String {
    if needs_quotes(text) || text.contains([',', '[', ']', '{', '}']) { format!("\"{}\"", escape(text)) } else { text.to_string() }
}

fn escape(text: &str) -> String {
    yaml_escape(text).replace('\n', "\\n").replace('\t', "\\t").replace('\r', "\\r")
}

fn needs_quotes(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.is_empty()
        || text != text.trim()
        || text.starts_with(['-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`'])
        || text.contains(": ")
        || text.contains(" #")
        || text.ends_with(':')
        || text.contains(['\n', '\t', '\r'])
        || ["true", "false", "yes", "no", "on", "off", "null", "~"].contains(&lower.as_str())
        // Numbers, and anything YAML might read as one — "0.3" must stay text, as OKF asks (§4).
        || text.parse::<f64>().is_ok()
        || text.starts_with("0x")
        || text.starts_with("0o")
        || lower == ".inf"
        || lower == ".nan"
}

fn scalar(value: &Yaml) -> Option<String> {
    let text = match value {
        Yaml::String(s) | Yaml::Real(s) => s.clone(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        _ => return None,
    };
    let text = text.trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

/// A `{ by, at }` mapping; an event without both is ignored (§5.2).
fn event(value: &Yaml) -> Option<Event> {
    let Yaml::Hash(map) = value else { return None };
    let by = map.get(&Yaml::String("by".into())).and_then(scalar)?;
    let at = map.get(&Yaml::String("at".into())).and_then(scalar)?;
    Some(Event { by, at })
}

/// A `{ id, title, resource }` mapping in `sources`; an entry without a non-empty `resource` is ignored (§5.1).
fn source_ref(value: &Yaml) -> Option<SourceRef> {
    let Yaml::Hash(map) = value else { return None };
    let resource = map.get(&Yaml::String("resource".into())).and_then(scalar)?;
    let id = map.get(&Yaml::String("id".into())).and_then(scalar);
    let title = map.get(&Yaml::String("title".into())).and_then(scalar);
    Some(SourceRef { id, title, resource })
}

/// Seconds since 1970 for the two RFC 3339 forms OKF allows (§5): a date, which is the start of that day in UTC, or a
/// date-time with `Z` or an offset.
pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    let date = text.get(..10)?;
    let (y, rest) = date.split_once('-')?;
    let (m, d) = rest.split_once('-')?;
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (i64, i64, i64) = (y.parse().ok()?, m.parse().ok()?, d.parse().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m, d);
    let time = &text[10..];
    if time.is_empty() {
        return Some(days * 86_400);
    }
    let time = time.strip_prefix(['T', 't', ' '])?;
    let hh: i64 = time.get(0..2)?.parse().ok()?;
    let mm: i64 = time.get(3..5)?.parse().ok()?;
    let ss: i64 = time.get(6..8)?.parse().ok()?;
    if time.get(2..3)? != ":" || time.get(5..6)? != ":" || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    let mut zone = &time[8..];
    if let Some(frac) = zone.strip_prefix('.') {
        let digits = frac.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        zone = &frac[digits..];
    }
    let offset = match zone {
        "Z" | "z" => 0,
        _ => {
            let sign = match zone.get(..1)? {
                "+" => 1,
                "-" => -1,
                _ => return None,
            };
            if zone.len() != 6 || zone.get(3..4)? != ":" {
                return None;
            }
            let oh: i64 = zone.get(1..3)?.parse().ok()?;
            let om: i64 = zone.get(4..6)?.parse().ok()?;
            sign * (oh * 3600 + om * 60)
        }
    };
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - offset)
}

/// Howard Hinnant's `days_from_civil`.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(key: &str, value: &str) -> FieldEdit {
        FieldEdit { key: key.to_string(), value: Some(FieldValue::Text(value.to_string())) }
    }

    fn list(key: &str, values: &[&str]) -> FieldEdit {
        FieldEdit { key: key.to_string(), value: Some(FieldValue::List(values.iter().map(|v| v.to_string()).collect())) }
    }

    fn remove(key: &str) -> FieldEdit {
        FieldEdit { key: key.to_string(), value: None }
    }

    const NOW: i64 = 1_780_000_000_000; // 2026-05-28

    #[test]
    fn a_plain_note_is_not_a_concept_and_has_nothing_to_show() {
        let f = fields("# Kestrel\n\nText.\n", NOW);
        assert!(!f.frontmatter && !f.concept);
        assert_eq!(f.tier, "unverified");
    }

    #[test]
    fn fields_are_read_the_way_an_okf_consumer_reads_them() {
        let f = fields(
            "---\ntype: Playbook\ntitle: \"Incident: freshness\"\ndescription: ''\ntags: oncall\nstatus: stable\nx-acme-owner: ana\n---\nbody\n",
            NOW,
        );
        assert!(f.concept);
        assert_eq!(f.kind.as_deref(), Some("Playbook"));
        assert_eq!(f.title.as_deref(), Some("Incident: freshness"));
        assert_eq!(f.description, None, "an empty string is absent");
        assert_eq!(f.tags, vec!["oncall"], "one value where a list belongs is a list of one");
        assert_eq!(f.other_keys, vec!["x-acme-owner"]);
    }

    #[test]
    fn only_current_human_reviews_make_a_concept_human_reviewed() {
        let reviewed = "---\ntype: Metric\ngenerated: { by: agent/x, at: \"2026-06-20T14:00:00Z\" }\nverified: { by: \"human:ana\", at: \"2026-06-25T09:00:00Z\" }\n---\n";
        let r = fields(reviewed, NOW);
        assert_eq!(r.tier, "human-reviewed");
        assert_eq!(r.generated, Some(Event { by: "agent/x".into(), at: "2026-06-20T14:00:00Z".into() }));
        assert_eq!(r.verified, vec![VerifiedEvent { by: "human:ana".into(), at: "2026-06-25T09:00:00Z".into(), current: true }]);

        let changed_since = "---\ntype: Metric\ngenerated: { by: reference_agent/gemini-2.5-pro, at: \"2026-09-02T10:00:00Z\" }\nverified:\n  - { by: \"human:jsmith\", at: \"2026-08-25T09:00:00Z\" }\n  - { by: \"process:finance-nightly\", at: \"2026-09-03T02:00:00Z\" }\n---\n";
        let f = fields(changed_since, NOW);
        assert_eq!(f.tier, "machine-confirmed");
        assert!(f.reviewed_before_change);
        assert_eq!(
            f.generated,
            Some(Event { by: "reference_agent/gemini-2.5-pro".into(), at: "2026-09-02T10:00:00Z".into() })
        );
        assert_eq!(
            f.verified,
            vec![
                VerifiedEvent { by: "human:jsmith".into(), at: "2026-08-25T09:00:00Z".into(), current: false },
                VerifiedEvent { by: "process:finance-nightly".into(), at: "2026-09-03T02:00:00Z".into(), current: true },
            ]
        );

        let team = "---\ntype: Metric\nverified: { by: \"team:finance\", at: \"2026-06-25\" }\n---\n";
        assert_eq!(fields(team, NOW).tier, "machine-confirmed", "a team is not a person");
    }

    #[test]
    fn an_unreadable_stale_after_is_never_fresh() {
        assert!(fields("---\ntype: A\nstale_after: \"2026-01-01\"\n---\n", NOW).stale);
        assert!(!fields("---\ntype: A\nstale_after: \"2027-01-01\"\n---\n", NOW).stale);
        assert!(fields("---\ntype: A\nstale_after: next spring\n---\n", NOW).stale);
    }

    #[test]
    fn times_in_both_rfc3339_forms_compare_correctly() {
        assert_eq!(parse_time("1970-01-02"), Some(86_400));
        assert_eq!(parse_time("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(parse_time("1970-01-01T00:00:01.5Z"), Some(1));
        assert_eq!(parse_time("2026-13-01"), None);
        assert_eq!(parse_time("1970-01-01T00:00:00"), None, "a date-time needs a zone");
    }

    #[test]
    fn editing_one_field_changes_only_its_line_and_keeps_everything_else() {
        let before = "---\ntype: Note\n# who owns this\nx-acme-owner: ana\ntags:\n  - a\n  - b\n\nsources:\n  - id: s\n    resource: https://e.com\n---\n# Body\n\n**untouched**\n";
        let after = set_fields(before, &[list("tags", &["a", "b, c", "true"]), text("title", "Budget: 2027")]).unwrap();
        assert_eq!(
            after,
            "---\ntype: Note\n# who owns this\nx-acme-owner: ana\ntags: [a, \"b, c\", \"true\"]\n\ntitle: \"Budget: 2027\"\nsources:\n  - id: s\n    resource: https://e.com\n---\n# Body\n\n**untouched**\n"
        );
        assert!(check(&after).errors.is_empty(), "{:?}", check(&after));
    }

    #[test]
    fn removing_a_field_drops_its_lines_but_type_cannot_go() {
        let before = "---\ntype: Note\nstatus: draft\ntags: [a]\n---\nbody";
        assert_eq!(set_fields(before, &[remove("status"), list("tags", &[])]).unwrap(), "---\ntype: Note\n---\nbody");
        assert!(set_fields(before, &[text("type", " ")]).is_err());
        assert!(set_fields(before, &[text("generated", "x")]).is_err(), "provenance is not the panel's to write");
        assert!(set_fields("no frontmatter", &[text("title", "x")]).is_err());
    }

    #[test]
    fn values_that_yaml_would_misread_are_quoted() {
        for (value, written) in [("0.3", "\"0.3\""), ("yes", "\"yes\""), ("a: b", "\"a: b\""), ("#tag", "\"#tag\""), ("say \"hi\"", "say \"hi\""), ("Plain words", "Plain words")] {
            let out = set_fields("---\ntype: A\n---\n", &[text("title", value)]).unwrap();
            assert!(out.contains(&format!("title: {written}\n")), "{value} → {out}");
            assert_eq!(fields(&out, NOW).title.as_deref(), Some(value), "{value} reads back as itself");
        }
    }

    #[test]
    fn making_a_concept_prepends_frontmatter_and_leaves_the_body_byte_for_byte() {
        let body = "# Kestrel\r\n\r\nThe **kestrel** sat on the gatepost.\r\n";
        let out = make_concept(body, &[text("type", "Field Note"), text("title", "Kestrel"), list("tags", &["birds"])], Some("human:ana"), "2026-12-15T06:00:00Z", None, false).unwrap();
        assert_eq!(
            out,
            "---\r\ntype: Field Note\r\ntitle: Kestrel\r\ntags: [birds]\r\ngenerated: { by: \"human:ana\", at: \"2026-12-15T06:00:00Z\" }\r\n---\r\n\r\n# Kestrel\r\n\r\nThe **kestrel** sat on the gatepost.\r\n"
        );
        assert!(out.ends_with(body));
        let f = fields(&out, NOW);
        assert!(f.concept && f.check.errors.is_empty());
        assert_eq!(f.tier, "unverified", "writing it is not reviewing it");
    }

    #[test]
    fn making_a_concept_can_record_verified_when_explicitly_requested() {
        let body = "# Kestrel\r\n\r\nObserved at dusk.\r\n";
        let out = make_concept(
            body,
            &[text("type", "Field Note"), text("title", "Kestrel")],
            Some("jsmith"),
            "2026-12-15T06:00:00Z",
            None,
            true,
        )
        .unwrap();
        assert_eq!(
            out,
            "---\r\ntype: Field Note\r\ntitle: Kestrel\r\ngenerated: { by: \"human:jsmith\", at: \"2026-12-15T06:00:00Z\" }\r\nverified: { by: \"human:jsmith\", at: \"2026-12-15T06:00:00Z\" }\r\n---\r\n\r\n# Kestrel\r\n\r\nObserved at dusk.\r\n"
        );
        let f = fields(&out, NOW);
        assert_eq!(f.tier, "human-reviewed");
        assert_eq!(f.verified, vec![VerifiedEvent { by: "human:jsmith".into(), at: "2026-12-15T06:00:00Z".into(), current: true }]);
        assert!(make_concept(body, &[text("type", "Field Note")], None, "2026-12-15T06:00:00Z", None, true).is_err());
    }

    #[test]
    fn a_note_that_opens_with_a_rule_is_plain_and_keeps_every_byte() {
        let note = "---\n\nMeeting notes\n---\n\nMore.\n";
        assert!(!fields(note, NOW).frontmatter);
        let out = make_concept(note, &[text("type", "Meeting Notes")], None, "2026-01-01", None, false).unwrap();
        assert_eq!(out, format!("---\ntype: Meeting Notes\n---\n\n{note}"));
        let commented = "---\n# just a remark\n---\nbody\n";
        assert!(make_concept(commented, &[text("type", "A")], None, "2026-01-01", None, false).unwrap().ends_with("---\nbody\n"));
    }

    #[test]
    fn making_a_concept_needs_a_type_and_refuses_a_concept() {
        assert!(make_concept("x", &[text("title", "T")], None, "2026-01-01", None, false).is_err());
        assert!(make_concept("---\ntype: A\n---\n", &[text("type", "B")], None, "2026-01-01", None, false).is_err());
        let typed = make_concept("---\nx-a: 1\n---\nbody", &[text("type", "B")], None, "2026-01-01", None, false).unwrap();
        assert_eq!(typed, "---\nx-a: 1\ntype: B\n---\nbody", "keys join an existing frontmatter, and no author means no generated");
    }

    #[test]
    fn making_a_concept_can_turn_wikilinks_into_links_and_keeps_crlf() {
        let files = vec!["projects/Data Platform.md".to_string()];
        let within = Within { rel: "meetings/call.md", files: &files };
        let note = "Call\r\n\r\ntalked about [[Data Platform]]\r\n";
        let out = make_concept(note, &[text("type", "Meeting Notes")], None, "2026-01-01", Some(within), false).unwrap();
        assert_eq!(out, "---\r\ntype: Meeting Notes\r\n---\r\n\r\nCall\r\n\r\ntalked about [Data Platform](../projects/Data%20Platform.md)\r\n");
    }

    #[test]
    fn stamping_generated_makes_an_older_review_not_current() {
        let reviewed = "---\ntype: Metric\ngenerated: { by: agent/x, at: \"2026-06-20T14:00:00Z\" }\nverified: { by: \"human:ana\", at: \"2026-06-25T09:00:00Z\" }\n---\nbody\n";
        let out = stamp_generated(reviewed, "ana", "2026-07-01T00:00:00Z").unwrap();
        assert_eq!(
            out,
            "---\ntype: Metric\ngenerated: { by: \"human:ana\", at: \"2026-07-01T00:00:00Z\" }\nverified: { by: \"human:ana\", at: \"2026-06-25T09:00:00Z\" }\n---\nbody\n"
        );
        let f = fields(&out, NOW);
        assert_eq!(f.tier, "unverified");
        assert!(f.reviewed_before_change);
        assert!(stamp_generated("# plain", "ana", "2026-07-01").is_err());
        assert!(stamp_generated(reviewed, "  ", "2026-07-01").is_err());
    }
}
