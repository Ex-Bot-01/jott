//! The tools the model may call, and how each one runs. The reading tools never write. The writing tools
//! (`create_note`, `append_to_note`, `edit_note`, `write_note`) are offered only when the person allowed changes in
//! Settings → Chat, and each change is planned first so the person can be shown it before anything is written.

use super::{ApprovalRequest, ChatSettings, Hit, Notes, Remote, TaskFilter, WritePolicy};
use crate::llm::ToolSpec;
use serde::Deserialize;
use serde_json::{json, Value};

pub const SEARCH: &str = "search_notes";
pub const READ: &str = "read_note";
pub const LIST: &str = "list_folder";
pub const RERANK: &str = "rerank_notes";
pub const NOW: &str = "current_time";
pub const INDEX: &str = "index_status";
pub const RECENT: &str = "recent_notes";
pub const TASKS: &str = "open_tasks";
pub const INFO: &str = "note_info";
pub const CREATE: &str = "create_note";
pub const APPEND: &str = "append_to_note";
pub const EDIT: &str = "edit_note";
pub const REPLACE: &str = "write_note";

/// Whether a tool changes the folder.
pub fn is_write(name: &str) -> bool {
    matches!(name, CREATE | APPEND | EDIT | REPLACE)
}

/// The tools on offer for this turn. `rerank` on the search exists only when np can rerank here, and `rerank_notes`
/// only when an external reranker is configured: a tool that cannot work is not offered.
pub fn specs(settings: &ChatSettings, remote: &Remote) -> Vec<ToolSpec> {
    let mut search_props = json!({
        "query": { "type": "string", "description": "Words or a question to search for." },
        "limit": { "type": "integer", "minimum": 1, "maximum": 20, "description": "How many notes to return." }
    });
    if settings.local_rerank {
        search_props["rerank"] = json!({
            "type": "boolean",
            "description": "Reorder the hits with the local ranking model. Slower; better when the first hits look off."
        });
    }
    let mut specs = vec![
        ToolSpec {
            name: SEARCH,
            description: "Search the notes in the folder. Returns paths, a snippet of each, and a score.",
            parameters: json!({ "type": "object", "properties": search_props, "required": ["query"] }),
        },
        ToolSpec {
            name: READ,
            description: "Read one note's text by its path, as returned by search_notes or list_folder. A long note \
                          comes in parts: when the answer says truncated, call again with offset set to next_offset.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0, "description": "Where to start, in characters. Default 0." }
                },
                "required": ["path"]
            }),
        },
        ToolSpec {
            name: LIST,
            description: "List the notes and folders directly inside a folder. Omit path for the top of the folder.",
            parameters: json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
        },
        ToolSpec {
            name: NOW,
            description: "The current local date, time, weekday, ISO week and time zone. Use it for any question about \
                          today, yesterday, last week or a date relative to now.",
            parameters: json!({ "type": "object", "properties": {} }),
        },
        ToolSpec {
            name: INDEX,
            description: "How far the search engine has got with this folder: how many notes it can find by meaning, \
                          how many only by their words, how many it has not reached yet, and whether the models are \
                          ready. Use it when a search finds less than expected.",
            parameters: json!({ "type": "object", "properties": {} }),
        },
        ToolSpec {
            name: RECENT,
            description: "The notes changed in the last few days, newest first, with when each changed.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "days": { "type": "integer", "minimum": 1, "maximum": 365, "description": "How far back. Default 7." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "description": "How many notes. Default 20." }
                }
            }),
        },
        ToolSpec {
            name: INFO,
            description: "A note's size, last change, word count and headings, without its text. Use it to decide \
                          whether a long note is worth reading in full.",
            parameters: json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }),
        },
    ];
    if settings.tasks {
        specs.push(ToolSpec {
            name: TASKS,
            description: "The open tasks (unticked checkboxes) in the notes, with the note, line and date each came \
                          from, newest first.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "folder": { "type": "string", "description": "Only tasks in notes under this folder." },
                    "since": { "type": "string", "description": "Only tasks dated on or after this day, YYYY-MM-DD." },
                    "until": { "type": "string", "description": "Only tasks dated on or before this day, YYYY-MM-DD." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Default 30." }
                }
            }),
        });
    }
    if remote.rerank.is_some() {
        specs.push(ToolSpec {
            name: RERANK,
            description: "Order notes you have already found by how well each answers a question, best first, \
                          using a ranking model. Useful after several searches.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "paths": { "type": "array", "items": { "type": "string" }, "minItems": 1 }
                },
                "required": ["query", "paths"]
            }),
        });
    }
    if settings.writes != WritePolicy::Off {
        specs.extend(write_specs());
    }
    specs
}

fn write_specs() -> [ToolSpec; 4] {
    let path = json!({ "type": "string", "description": "The note's path inside the folder, ending in .md, e.g. projects/garden.md. Folders are made as needed." });
    [
        ToolSpec {
            name: CREATE,
            description: "Create a new note with the given Markdown text. Refused when a note already exists there.",
            parameters: json!({
                "type": "object",
                "properties": { "path": path, "text": { "type": "string", "description": "The whole Markdown text." } },
                "required": ["path", "text"]
            }),
        },
        ToolSpec {
            name: APPEND,
            description: "Add Markdown text to the end of an existing note, keeping everything already in it.",
            parameters: json!({
                "type": "object",
                "properties": { "path": path, "text": { "type": "string", "description": "The text to add at the end." } },
                "required": ["path", "text"]
            }),
        },
        ToolSpec {
            name: EDIT,
            description: "Replace one exact passage of an existing note with new text. `find` must appear exactly once \
                          in the note, copied character for character from read_note.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": path,
                    "find": { "type": "string", "description": "The exact text to replace." },
                    "replace": { "type": "string", "description": "The text to put in its place. Empty removes it." }
                },
                "required": ["path", "find", "replace"]
            }),
        },
        ToolSpec {
            name: REPLACE,
            description: "Replace a note's whole text, or create the note when it does not exist. Use only when the \
                          person asked for a rewrite; prefer append_to_note or edit_note.",
            parameters: json!({
                "type": "object",
                "properties": { "path": path, "text": { "type": "string", "description": "The note's new, complete text." } },
                "required": ["path", "text"]
            }),
        },
    ]
}

/// What running one call produced: the text handed back to the model, a short account for the window, and the
/// notes it touched.
#[derive(Debug, Clone, PartialEq)]
pub struct Ran {
    pub result: String,
    /// "searched "buzzards" · 4 notes", for the folded account under the answer.
    pub summary: String,
    /// Notes the model read, which become links under the answer.
    pub read: Vec<String>,
}

#[derive(Deserialize)]
struct SearchArgs {
    query: String,
    limit: Option<u8>,
    #[serde(default)]
    rerank: bool,
}

#[derive(Deserialize)]
struct PathArg {
    path: Option<String>,
}

#[derive(Deserialize)]
struct ReadArgs {
    path: Option<String>,
    offset: Option<u64>,
}

#[derive(Deserialize)]
struct TextArgs {
    path: String,
    text: String,
}

#[derive(Deserialize)]
struct EditArgs {
    path: String,
    find: String,
    replace: String,
}

#[derive(Deserialize)]
struct RecentArgs {
    days: Option<u32>,
    limit: Option<u32>,
}

#[derive(Deserialize)]
struct RerankArgs {
    query: String,
    paths: Vec<String>,
}

/// Runs one call. A bad call (unknown tool, arguments that do not parse, a path outside the folder) is answered with
/// an error the model can read and correct, not a failed turn.
pub async fn run<N: Notes>(notes: &N, remote: &Remote, settings: &ChatSettings, name: &str, arguments: &str) -> Ran {
    match name {
        SEARCH => match serde_json::from_str::<SearchArgs>(arguments) {
            Ok(args) => search(notes, settings, args).await,
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        READ => match serde_json::from_str::<ReadArgs>(arguments) {
            Ok(ReadArgs { path: Some(path), offset }) => read(notes, settings, &path, offset.unwrap_or(0) as usize),
            Ok(_) => refused(name, "a path is required".to_string()),
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        LIST => match serde_json::from_str::<PathArg>(arguments) {
            Ok(PathArg { path }) => list(notes, path.as_deref().unwrap_or("")),
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        RERANK if remote.rerank.is_some() => match serde_json::from_str::<RerankArgs>(arguments) {
            Ok(args) => rerank(notes, remote, settings, args).await,
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        NOW => {
            let now = settings.local_time.now_json(settings.now_ms());
            let summary = format!("checked the time · {} {}", now["weekday"].as_str().unwrap_or(""), now["date"].as_str().unwrap_or(""));
            Ran { result: now.to_string(), summary, read: Vec::new() }
        }
        INDEX => match notes.index_status().await {
            Ok(status) => {
                let summary = format!(
                    "checked the index · {} of {} notes found by meaning",
                    status["embedded"].as_u64().unwrap_or(0),
                    status["notes"].as_u64().unwrap_or(0)
                );
                Ran { result: status.to_string(), summary, read: Vec::new() }
            }
            Err(why) => refused(INDEX, why),
        },
        RECENT => match serde_json::from_str::<RecentArgs>(arguments) {
            Ok(args) => recent(notes, settings, args),
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        INFO => match serde_json::from_str::<PathArg>(arguments) {
            Ok(PathArg { path: Some(path) }) => info(notes, settings, &path),
            Ok(_) => refused(name, "a path is required".to_string()),
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        TASKS if settings.tasks => match serde_json::from_str::<TaskFilter>(arguments) {
            Ok(mut filter) => {
                filter.limit = Some(filter.limit.unwrap_or(30).clamp(1, 100));
                match notes.open_tasks(filter).await {
                    Ok(tasks) => {
                        let shown = tasks["tasks"].as_array().map_or(0, Vec::len);
                        let summary = format!("listed {shown} open {}", if shown == 1 { "task" } else { "tasks" });
                        Ran { result: tasks.to_string(), summary, read: Vec::new() }
                    }
                    Err(why) => refused(TASKS, why),
                }
            }
            Err(e) => refused(name, format!("the arguments did not parse: {e}")),
        },
        other => refused(other, "there is no such tool".to_string()),
    }
}

/// What the window shows while a call runs. Arguments that do not parse still get a line: the call is running either
/// way, and its step will say what went wrong.
pub fn working_line(name: &str, arguments: &str) -> String {
    let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        SEARCH => format!("searching \u{201c}{}\u{201d}", text("query")),
        READ => format!("reading {}", text("path")),
        LIST => {
            let path = text("path");
            if path.is_empty() { "listing the top folder".to_string() } else { format!("listing {path}") }
        }
        RERANK => "ranking notes".to_string(),
        NOW => "checking the time".to_string(),
        INDEX => "checking the index".to_string(),
        RECENT => "looking for recent notes".to_string(),
        TASKS => "listing open tasks".to_string(),
        INFO => format!("looking at {}", text("path")),
        CREATE => format!("creating {}", text("path")),
        APPEND => format!("adding to {}", text("path")),
        EDIT => format!("editing {}", text("path")),
        REPLACE => format!("rewriting {}", text("path")),
        other => format!("running {other}"),
    }
}

fn recent<N: Notes>(notes: &N, settings: &ChatSettings, args: RecentArgs) -> Ran {
    let days = args.days.unwrap_or(7).clamp(1, 365);
    let limit = args.limit.unwrap_or(20).clamp(1, 50) as usize;
    match notes.changed() {
        Ok(mut changed) => {
            let since = settings.now_ms() - i64::from(days) * 86_400_000;
            changed.retain(|(_, ms)| *ms >= since);
            changed.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let total = changed.len();
            changed.truncate(limit);
            let listed: Vec<Value> =
                changed.iter().map(|(path, ms)| json!({ "path": path, "changed": settings.local_time.stamp(*ms) })).collect();
            let mut result = json!({ "days": days, "notes": listed });
            if total > limit {
                result["more"] = json!(total - limit);
            }
            Ran {
                summary: format!("looked for notes changed in {days} {} · {total} found", if days == 1 { "day" } else { "days" }),
                result: result.to_string(),
                read: Vec::new(),
            }
        }
        Err(why) => refused(RECENT, why),
    }
}

fn info<N: Notes>(notes: &N, settings: &ChatSettings, path: &str) -> Ran {
    match notes.read(path) {
        Ok(text) => {
            let mut result = super::local::note_facts(&text);
            result["path"] = json!(path);
            if let Some((_, ms)) = notes.changed().ok().and_then(|all| all.into_iter().find(|(p, _)| p == path)) {
                result["changed"] = json!(settings.local_time.stamp(ms));
            }
            let words = result["words"].as_u64().unwrap_or(0);
            Ran { summary: format!("looked at {path} · {words} words"), result: result.to_string(), read: Vec::new() }
        }
        Err(why) => refused(INFO, why),
    }
}

fn refused(name: &str, why: String) -> Ran {
    Ran { result: json!({ "error": why }).to_string(), summary: format!("{name} failed: {why}"), read: Vec::new() }
}

async fn search<N: Notes>(notes: &N, settings: &ChatSettings, args: SearchArgs) -> Ran {
    let limit = args.limit.unwrap_or(settings.notes_per_search).clamp(1, 20);
    let rerank = args.rerank && settings.local_rerank;
    match notes.search(&args.query, limit, rerank).await {
        Ok(found) => {
            let hits: Vec<Value> = found.hits.iter().map(hit_json).collect();
            let mut result = json!({ "hits": hits });
            if rerank {
                result["reranked"] = json!(found.reranked);
            }
            if let Some(note) = &found.note {
                result["note"] = json!(note);
            }
            let ranked = if found.reranked {
                " · reranked"
            } else if rerank && found.note.is_some() {
                " · without reranking"
            } else {
                ""
            };
            Ran {
                result: result.to_string(),
                summary: format!("searched \u{201c}{}\u{201d} · {} {}{ranked}", args.query, found.hits.len(), plural(found.hits.len())),
                read: Vec::new(),
            }
        }
        Err(why) => refused(SEARCH, why),
    }
}

fn hit_json(hit: &Hit) -> Value {
    json!({ "path": hit.path, "snippet": hit.snippet, "score": (hit.score * 1000.0).round() / 1000.0 })
}

fn read<N: Notes>(notes: &N, settings: &ChatSettings, path: &str, offset: usize) -> Ran {
    match notes.read(path) {
        Ok(text) => {
            let total = text.chars().count();
            if offset > 0 && offset >= total {
                return refused(READ, format!("{path} has {total} characters, so there is nothing at offset {offset}"));
            }
            let rest: String = if offset == 0 { text } else { text.chars().skip(offset).collect() };
            let (part, truncated) = cap(&rest, settings.read_cap);
            let shown = part.chars().count();
            let mut result = json!({ "path": path, "text": part });
            if offset > 0 {
                result["offset"] = json!(offset);
            }
            if truncated {
                result["truncated"] = json!(true);
                result["next_offset"] = json!(offset + shown);
                result["total_characters"] = json!(total);
            }
            let summary = if offset == 0 && !truncated {
                format!("read {path}")
            } else {
                format!("read {path} · characters {}–{} of {total}", offset + 1, offset + shown)
            };
            Ran { result: result.to_string(), summary, read: vec![path.to_string()] }
        }
        Err(why) => refused(READ, why),
    }
}

/// A change the model asked for, worked out against the note as it is now but not yet written.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// `create`, `append`, `edit` or `replace`.
    pub action: &'static str,
    pub path: String,
    /// The note's whole text once the change is made.
    pub text: String,
    pub removed: Option<String>,
    pub added: String,
    /// The note as it was when the change was planned; `None` when there was no note.
    pub base: Option<String>,
    /// The call it came from, so it can be worked out again against a note that changed meanwhile.
    pub tool: String,
    pub arguments: String,
}

/// How much of a change the approval card carries. The note itself is written in full either way.
const PREVIEW_CAP: usize = 20_000;

impl Plan {
    /// "create ideas/garden.md"
    pub fn summary(&self) -> String {
        let verb = match self.action {
            "create" => "create",
            "append" => "add to",
            "edit" => "edit",
            _ => "rewrite",
        };
        format!("{verb} {}", self.path)
    }

    pub fn request(&self, id: u64) -> ApprovalRequest {
        ApprovalRequest {
            id,
            action: self.action,
            path: self.path.clone(),
            summary: self.summary(),
            removed: self.removed.as_deref().map(preview),
            added: preview(&self.added),
        }
    }
}

fn preview(text: &str) -> String {
    match cap(text, PREVIEW_CAP) {
        (shown, true) => format!("{shown}\n[…]"),
        (shown, false) => shown,
    }
}

/// Works out what a writing tool would do, without doing it. A call that cannot work (a path outside the folder, a
/// note that is not there, a passage that is not found) comes back as the answer the model reads.
pub fn plan_write<N: Notes>(notes: &N, name: &str, arguments: &str) -> Result<Plan, Ran> {
    let parse_error = |e: serde_json::Error| refused(name, format!("the arguments did not parse: {e}"));
    let plan = |action: &'static str, path: String, text: String, removed: Option<String>, added: String, base: Option<String>| Plan {
        action,
        path,
        text,
        removed,
        added,
        base,
        tool: name.to_string(),
        arguments: arguments.to_string(),
    };
    match name {
        CREATE => {
            let args: TextArgs = serde_json::from_str(arguments).map_err(parse_error)?;
            let path = note_path(&args.path).map_err(|why| refused(name, why))?;
            if notes.exists(&path).map_err(|why| refused(name, why))? {
                return Err(refused(
                    name,
                    format!("there is already a note at {path}; use append_to_note or edit_note to change it"),
                ));
            }
            Ok(plan("create", path, ending_in_newline(&args.text), None, args.text, None))
        }
        APPEND => {
            let args: TextArgs = serde_json::from_str(arguments).map_err(parse_error)?;
            let path = note_path(&args.path).map_err(|why| refused(name, why))?;
            let current = existing(notes, name, &path)?;
            if args.text.trim().is_empty() {
                return Err(refused(name, "there is no text to add".to_string()));
            }
            let gap = if current.is_empty() || current.ends_with("\n\n") || current.ends_with("\r\n\r\n") {
                ""
            } else if current.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let text = ending_in_newline(&format!("{current}{gap}{}", args.text));
            Ok(plan("append", path, text, None, args.text, Some(current)))
        }
        EDIT => {
            let args: EditArgs = serde_json::from_str(arguments).map_err(parse_error)?;
            let path = note_path(&args.path).map_err(|why| refused(name, why))?;
            let current = existing(notes, name, &path)?;
            if args.find.is_empty() {
                return Err(refused(name, "`find` is empty; copy the passage to replace from read_note".to_string()));
            }
            let (find, replace) = matching_line_endings(&current, &args.find, &args.replace);
            match current.matches(find.as_str()).count() {
                0 => Err(refused(
                    name,
                    format!("the passage to replace is not in {path}; read the note again and copy it exactly"),
                )),
                1 => {
                    let text = current.replacen(find.as_str(), &replace, 1);
                    Ok(plan("edit", path, text, Some(args.find), args.replace, Some(current)))
                }
                n => Err(refused(
                    name,
                    format!("the passage to replace appears {n} times in {path}; include more of the text around it"),
                )),
            }
        }
        REPLACE => {
            let args: TextArgs = serde_json::from_str(arguments).map_err(parse_error)?;
            let path = note_path(&args.path).map_err(|why| refused(name, why))?;
            if !notes.exists(&path).map_err(|why| refused(name, why))? {
                return Ok(plan("create", path, ending_in_newline(&args.text), None, args.text, None));
            }
            let current = existing(notes, name, &path)?;
            Ok(plan("replace", path, ending_in_newline(&args.text), Some(current.clone()), args.text, Some(current)))
        }
        other => Err(refused(other, "there is no such tool".to_string())),
    }
}

/// Writes a planned change. Answers what the model is told, and the path when something was written.
///
/// The person may have been asked for a while, typing in that very note meanwhile, so the note is read again first.
/// When it changed, an addition or an edit of one passage is worked out again against the note as it is now — that is
/// still the change the person allowed — and a whole rewrite or a new note is not written at all, because it would
/// replace text nobody was shown.
pub fn apply_write<N: Notes>(notes: &N, plan: &Plan) -> (Ran, Option<String>) {
    let now = match notes.exists(&plan.path) {
        Ok(true) => match notes.read(&plan.path) {
            Ok(text) => Some(text),
            Err(why) => return (refused(name_for(plan.action), why), None),
        },
        Ok(false) => None,
        Err(why) => return (refused(name_for(plan.action), why), None),
    };
    let fresh;
    let plan = if now == plan.base {
        plan
    } else if matches!(plan.action, "append" | "edit") {
        match plan_write(notes, &plan.tool, &plan.arguments) {
            Ok(again) => {
                fresh = again;
                &fresh
            }
            Err(ran) => return (ran, None),
        }
    } else {
        let why = format!(
            "{} changed while the person was being asked, so nothing was written; read it again before changing it",
            plan.path
        );
        return (refused(name_for(plan.action), why), None);
    };
    match notes.write(&plan.path, &plan.text) {
        Ok(()) => {
            let done = match plan.action {
                "create" => "created",
                "append" => "added to",
                "edit" => "edited",
                _ => "rewrote",
            };
            let ran = Ran {
                result: json!({ "ok": true, "path": plan.path, "characters": plan.text.chars().count() }).to_string(),
                summary: format!("{done} {}", plan.path),
                read: Vec::new(),
            };
            (ran, Some(plan.path.clone()))
        }
        Err(why) => (refused(name_for(plan.action), why), None),
    }
}
/// What the model is told when the person said no.
pub fn declined(plan: &Plan) -> Ran {
    Ran {
        result: json!({ "error": "the person declined this change; do not make it again unless they ask" }).to_string(),
        summary: format!("not allowed: {}", plan.summary()),
        read: Vec::new(),
    }
}

fn name_for(action: &str) -> &'static str {
    match action {
        "create" => CREATE,
        "append" => APPEND,
        "edit" => EDIT,
        _ => REPLACE,
    }
}

fn existing<N: Notes>(notes: &N, name: &str, path: &str) -> Result<String, Ran> {
    if !notes.exists(path).map_err(|why| refused(name, why))? {
        return Err(refused(name, format!("there is no note at {path}; use create_note to make it")));
    }
    notes.read(path).map_err(|why| refused(name, why))
}

/// A path the model may write: inside the folder, with `/`, and a Markdown note. A name without an extension gets
/// `.md`, because that is what the model meant; any other extension is refused.
pub fn note_path(raw: &str) -> Result<String, String> {
    let path = raw.trim().replace('\\', "/");
    let path = path.trim_start_matches("./").trim_start_matches('/').to_string();
    if path.is_empty() || path.ends_with('/') {
        return Err("a note path is required, e.g. ideas/garden.md".to_string());
    }
    if path.split('/').any(|part| part == ".." || part == "." || part.is_empty()) {
        return Err(format!("{raw} is not a path inside the folder"));
    }
    let name = path.rsplit('/').next().unwrap_or(&path);
    match name.rsplit_once('.') {
        Some((_, ext)) if ext.eq_ignore_ascii_case("md") => Ok(path),
        Some((stem, ext)) if !stem.is_empty() && !ext.contains(' ') && ext.len() <= 5 => {
            Err(format!("only Markdown notes (.md) can be written, not .{ext}"))
        }
        _ => Ok(format!("{path}.md")),
    }
}

fn ending_in_newline(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

/// A note written on Windows has `\r\n`, and a model copying a passage out of read_note's JSON often sends `\n`. When
/// the passage is only found with the note's own line endings, both halves get them.
fn matching_line_endings(current: &str, find: &str, replace: &str) -> (String, String) {
    if current.contains(find) || !current.contains("\r\n") || find.contains("\r\n") || !find.contains('\n') {
        return (find.to_string(), replace.to_string());
    }
    (find.replace('\n', "\r\n"), replace.replace("\r\n", "\n").replace('\n', "\r\n"))
}

fn list<N: Notes>(notes: &N, folder: &str) -> Ran {
    let folder = folder.trim_matches('/');
    match notes.list() {
        Ok(entries) => {
            let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
            let children: Vec<Value> = entries
                .iter()
                .filter(|(rel, _)| rel.starts_with(&prefix) && !rel[prefix.len()..].is_empty() && !rel[prefix.len()..].contains('/'))
                .map(|(rel, folder)| json!({ "path": rel, "kind": if *folder { "folder" } else { "note" } }))
                .collect();
            if children.is_empty() && !folder.is_empty() && !entries.iter().any(|(rel, is_folder)| *is_folder && rel == folder) {
                return refused(LIST, format!("there is no folder {folder}"));
            }
            let shown = if folder.is_empty() { "the top folder".to_string() } else { folder.to_string() };
            Ran {
                summary: format!("listed {shown} · {} {}", children.len(), if children.len() == 1 { "entry" } else { "entries" }),
                result: json!({ "folder": folder, "entries": children }).to_string(),
                read: Vec::new(),
            }
        }
        Err(why) => refused(LIST, why),
    }
}

async fn rerank<N: Notes>(notes: &N, remote: &Remote, settings: &ChatSettings, args: RerankArgs) -> Ran {
    let Some((endpoint, token)) = &remote.rerank else { return refused(RERANK, "there is no such tool".into()) };
    let mut paths: Vec<String> = Vec::new();
    for path in args.paths {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths.truncate(settings.rerank_max_docs);
    // A path that cannot be read is reported and left out, so one bad path does not sink the ranking.
    let mut kept = Vec::new();
    let mut documents = Vec::new();
    let mut unreadable = Vec::new();
    for path in paths {
        match notes.read(&path) {
            Ok(text) => {
                documents.push(cap(&rerank_text(&path, &text), settings.rerank_doc_cap).0);
                kept.push(path);
            }
            Err(_) => unreadable.push(path),
        }
    }
    if kept.is_empty() {
        return refused(RERANK, "none of those paths could be read".into());
    }
    match remote.client.rerank(endpoint, token.as_deref(), &args.query, &documents).await {
        Ok(ranked) => {
            let mut ordered: Vec<Value> = ranked
                .iter()
                .map(|r| json!({ "path": kept[r.index], "score": (r.score * 1000.0).round() / 1000.0 }))
                .collect();
            // A server that drops documents from its answer still leaves them in the list, last.
            for (i, path) in kept.iter().enumerate() {
                if !ranked.iter().any(|r| r.index == i) {
                    ordered.push(json!({ "path": path, "score": null }));
                }
            }
            let mut result = json!({ "ranked": ordered });
            if !unreadable.is_empty() {
                result["unreadable"] = json!(unreadable);
            }
            Ran {
                result: result.to_string(),
                summary: format!("ranked {} {} for \u{201c}{}\u{201d}", kept.len(), plural(kept.len()), args.query),
                read: Vec::new(),
            }
        }
        // The model can carry on without the ranking, so it gets the reason and the paths as they came.
        Err(e) => Ran {
            result: json!({ "error": format!("the ranking model could not be used: {e}"), "paths": kept }).to_string(),
            summary: format!("ranking failed: {e}"),
            read: Vec::new(),
        },
    }
}

/// What the reranker reads: the note's name, a newline, and its body without front matter, the way np's
/// `search.rerank_text = "title-body"` does.
fn rerank_text(path: &str, text: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    let name = name.strip_suffix(".md").unwrap_or(name);
    format!("{name}\n{}", strip_front_matter(text).trim_start())
}

fn strip_front_matter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return text };
    for (offset, line) in line_offsets(rest) {
        if line.trim_end() == "---" {
            let end = offset + line.len();
            return rest[end..].trim_start_matches(['\r', '\n']);
        }
    }
    text
}

fn line_offsets(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    text.split_inclusive('\n').map(move |line| {
        let here = at;
        at += line.len();
        (here, line.trim_end_matches(['\n', '\r']))
    })
}

/// At most `limit` characters, cut at a character boundary, and whether anything was cut.
pub(crate) fn cap(text: &str, limit: usize) -> (String, bool) {
    match text.char_indices().nth(limit) {
        Some((at, _)) => (text[..at].to_string(), true),
        None => (text.to_string(), false),
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        "note"
    } else {
        "notes"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn front_matter_is_left_out_of_what_the_reranker_reads() {
        assert_eq!(rerank_text("field-log/2026-11-14.md", "---\ntags: [x]\n---\n\nWind from the east."), "2026-11-14\nWind from the east.");
        assert_eq!(rerank_text("a.txt", "No front matter."), "a.txt\nNo front matter.");
        assert_eq!(strip_front_matter("---\nnever closed"), "---\nnever closed");
    }

    #[test]
    fn a_cap_counts_characters_not_bytes() {
        assert_eq!(cap("größe", 3), ("grö".to_string(), true));
        assert_eq!(cap("ab", 3), ("ab".to_string(), false));
    }
}
