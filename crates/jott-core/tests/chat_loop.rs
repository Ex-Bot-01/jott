//! One chat turn end to end against a fake model server and a folder held in memory: which tools are offered, what
//! the model is handed back, when the loop stops, and what happens when a server cannot call tools.

mod llm_fake;

use jott_core::chat::{
    self, local::LocalTime, tools, ApprovalRequest, Approvals, ChatEvent, ChatSettings, Found, Hit, Notes, Remote, TaskFilter, WritePolicy,
};
use jott_core::llm::{Endpoint, LlmClient, LlmError, Role};
use llm_fake::{fake, json_answer, sse_answer};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

/// A folder of notes in memory. Search matches a note when its text contains the query, case aside.
struct MemNotes {
    notes: BTreeMap<String, String>,
    searches: Mutex<Vec<(String, u8, bool)>>,
}

impl MemNotes {
    fn new(notes: &[(&str, &str)]) -> Self {
        Self { notes: notes.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect(), searches: Mutex::new(Vec::new()) }
    }
}

impl Notes for MemNotes {
    async fn search(&self, query: &str, limit: u8, rerank: bool) -> Result<Found, String> {
        self.searches.lock().unwrap().push((query.to_string(), limit, rerank));
        let q = query.to_lowercase();
        let hits = self
            .notes
            .iter()
            .filter(|(_, text)| q.split_whitespace().any(|w| text.to_lowercase().contains(w)))
            .take(limit as usize)
            .map(|(path, text)| Hit { path: path.clone(), snippet: Some(text.chars().take(30).collect()), score: 0.5 })
            .collect();
        Ok(Found { hits, reranked: rerank, note: None })
    }
    fn read(&self, rel: &str) -> Result<String, String> {
        self.notes.get(rel).cloned().ok_or_else(|| format!("{rel} is not a note in this folder"))
    }
    fn list(&self) -> Result<Vec<(String, bool)>, String> {
        let mut out: Vec<(String, bool)> = Vec::new();
        for path in self.notes.keys() {
            if let Some((folder, _)) = path.rsplit_once('/') {
                if !out.iter().any(|(p, _)| p == folder) {
                    out.push((folder.to_string(), true));
                }
            }
            out.push((path.clone(), false));
        }
        Ok(out)
    }
    fn name(&self) -> String {
        "Birds".to_string()
    }
}

fn folder() -> MemNotes {
    MemNotes::new(&[
        ("kestrel.md", "The kestrel sat on the gatepost."),
        ("field-log/2026-11-14.md", "---\ntags: [walk]\n---\nWind from the east. Two buzzards over the plantation."),
        ("field-log/2026-11-15.md", "Frost. No kestrel."),
    ])
}

fn remote(base: &str) -> Remote {
    Remote { client: LlmClient::new(), chat: Endpoint::new(base, "qwen3").unwrap(), chat_token: None, rerank: None }
}

fn call(id: &str, name: &str, args: Value) -> String {
    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]}).to_string()
}

fn text(words: &str) -> String {
    json!({"choices":[{"delta":{"content":words},"finish_reason":"stop"}]}).to_string()
}

fn tool_names(body: &Value) -> Vec<String> {
    body["tools"].as_array().map(|t| t.iter().map(|t| t["function"]["name"].as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

#[tokio::test]
async fn the_model_searches_reads_and_answers_and_the_conversation_keeps_every_step() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&call("c1", "search_notes", json!({"query": "buzzards"}))]),
        sse_answer(&[&call("c2", "read_note", json!({"path": "field-log/2026-11-14.md"}))]),
        sse_answer(&[&text("Two buzzards, on 14 November (`field-log/2026-11-14.md`).")]),
    ])
    .await;
    let notes = folder();
    let mut history = Vec::new();
    let mut events = Vec::new();
    let outcome = chat::run_turn(&notes, &remote(&base), &ChatSettings::default(), &mut history, "When did I see buzzards?", |e| events.push(e))
        .await
        .unwrap();

    assert_eq!(outcome.used, vec!["field-log/2026-11-14.md"]);
    assert!(!outcome.tools_refused);
    assert_eq!(
        events,
        vec![
            ChatEvent::Working("searching \u{201c}buzzards\u{201d}".into()),
            ChatEvent::Step("searched \u{201c}buzzards\u{201d} · 1 note".into()),
            ChatEvent::Working("reading field-log/2026-11-14.md".into()),
            ChatEvent::Step("read field-log/2026-11-14.md".into()),
            ChatEvent::Text("Two buzzards, on 14 November (`field-log/2026-11-14.md`).".into()),
        ]
    );
    let roles: Vec<Role> = history.iter().map(|m| m.role).collect();
    assert_eq!(roles, [Role::System, Role::User, Role::Assistant, Role::Tool, Role::Assistant, Role::Tool, Role::Assistant]);
    assert!(history[0].content.as_deref().unwrap().contains("\u{201c}Birds\u{201d}"), "the prompt names the folder");
    assert_eq!(notes.searches.lock().unwrap()[0], ("buzzards".to_string(), 8, false), "the default limit, and no rerank np cannot do");

    let first = seen.recv().await.unwrap().json();
    assert_eq!(
        tool_names(&first),
        ["search_notes", "read_note", "list_folder", "current_time", "index_status", "recent_notes", "note_info"],
        "no rerank tool without a rerank endpoint, and no task tool without an np that keeps tasks"
    );
    assert!(first["tools"][0]["function"]["parameters"]["properties"].get("rerank").is_none());

    let second = seen.recv().await.unwrap().json();
    let tool_reply = &second["messages"][3];
    assert_eq!(tool_reply["role"], "tool");
    assert_eq!(tool_reply["tool_call_id"], "c1");
    let hits: Value = serde_json::from_str(tool_reply["content"].as_str().unwrap()).unwrap();
    assert_eq!(hits["hits"][0]["path"], "field-log/2026-11-14.md");

    let third = seen.recv().await.unwrap().json();
    let read: Value = serde_json::from_str(third["messages"][5]["content"].as_str().unwrap()).unwrap();
    assert!(read["text"].as_str().unwrap().contains("Two buzzards"));
}

#[tokio::test]
async fn a_second_turn_carries_the_first_and_a_failed_turn_leaves_the_conversation_alone() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&text("Hello.")]),
        json_answer("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#),
        sse_answer(&[&text("Still here.")]),
    ])
    .await;
    let notes = folder();
    let remote = remote(&base);
    let settings = ChatSettings::default();
    let mut history = Vec::new();
    chat::run_turn(&notes, &remote, &settings, &mut history, "Hi", |_| {}).await.unwrap();
    assert_eq!(history.len(), 3);

    let failed = chat::run_turn(&notes, &remote, &settings, &mut history, "Again", |_| {}).await;
    assert_eq!(failed, Err(LlmError::Unauthorized));
    assert_eq!(history.len(), 3, "the failed question is not left dangling");

    chat::run_turn(&notes, &remote, &settings, &mut history, "Are you there?", |_| {}).await.unwrap();
    let _ = seen.recv().await;
    let _ = seen.recv().await;
    let third = seen.recv().await.unwrap().json();
    let sent: Vec<&str> = third["messages"].as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap_or("")).collect();
    assert_eq!(&sent[1..], ["Hi", "Hello.", "Are you there?"]);
}

#[tokio::test]
async fn a_bad_call_is_answered_to_the_model_rather_than_failing_the_turn() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&call("c1", "read_note", json!({"path": "../secrets.txt"}))]),
        sse_answer(&[&call("c2", "delete_note", json!({"path": "kestrel.md"}))]),
        sse_answer(&[&text("I could not read that.")]),
    ])
    .await;
    let mut events = Vec::new();
    let outcome =
        chat::run_turn(&folder(), &remote(&base), &ChatSettings::default(), &mut Vec::new(), "Read it", |e| events.push(e)).await.unwrap();
    assert!(outcome.used.is_empty());
    let _ = seen.recv().await;
    let second = seen.recv().await.unwrap().json();
    assert!(second["messages"][3]["content"].as_str().unwrap().contains("not a note in this folder"));
    let third = seen.recv().await.unwrap().json();
    assert!(third["messages"][5]["content"].as_str().unwrap().contains("no such tool"));
    assert!(matches!(&events[2], ChatEvent::Working(s) if s == "running delete_note"));
    assert!(matches!(&events[3], ChatEvent::Step(s) if s.starts_with("delete_note failed")));
}

#[tokio::test]
async fn after_the_round_limit_the_model_must_answer_without_tools() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&call("c1", "search_notes", json!({"query": "kestrel"}))]),
        sse_answer(&[&call("c2", "search_notes", json!({"query": "kestrel again"}))]),
        sse_answer(&[&text("Here is what I found.")]),
    ])
    .await;
    let settings = ChatSettings { max_rounds: 2, ..ChatSettings::default() };
    let mut events = Vec::new();
    let outcome = chat::run_turn(&folder(), &remote(&base), &settings, &mut Vec::new(), "kestrel?", |e| events.push(e)).await.unwrap();
    assert_eq!(outcome.text, "Here is what I found.");
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Notice(n) if n.contains("which is the limit"))));
    let _ = seen.recv().await;
    assert!(seen.recv().await.unwrap().json().get("tools").is_some());
    assert!(seen.recv().await.unwrap().json().get("tools").is_none(), "the last ask offers no tools");
}

#[tokio::test]
async fn a_server_without_tool_calling_gets_the_best_notes_in_the_message_instead() {
    let (base, mut seen) = fake(vec![
        json_answer("400 Bad Request", r#"{"error":{"message":"gemma2 does not support tools"}}"#),
        sse_answer(&[&text("Two buzzards (`field-log/2026-11-14.md`).")]),
    ])
    .await;
    let mut history = Vec::new();
    let mut events = Vec::new();
    let outcome =
        chat::run_turn(&folder(), &remote(&base), &ChatSettings::default(), &mut history, "buzzards", |e| events.push(e)).await.unwrap();

    assert!(outcome.tools_refused);
    assert_eq!(outcome.used, vec!["field-log/2026-11-14.md"]);
    assert!(matches!(&events[0], ChatEvent::Notice(n) if n.contains("cannot call tools")));
    let roles: Vec<Role> = history.iter().map(|m| m.role).collect();
    assert_eq!(roles, [Role::System, Role::User, Role::Assistant], "the refused attempt is not in the conversation");

    let _ = seen.recv().await;
    let retry = seen.recv().await.unwrap().json();
    assert!(retry.get("tools").is_none());
    let message = retry["messages"][1]["content"].as_str().unwrap();
    assert!(message.contains("### `field-log/2026-11-14.md`") && message.contains("Two buzzards"), "{message}");
    assert!(message.ends_with("Question: buzzards"));
}

#[tokio::test]
async fn with_tools_off_the_turn_searches_first_without_asking() {
    let (base, mut seen) = fake(vec![sse_answer(&[&text("Nothing about owls.")])]).await;
    let settings = ChatSettings { use_tools: false, ..ChatSettings::default() };
    let outcome = chat::run_turn(&folder(), &remote(&base), &settings, &mut Vec::new(), "owls", |_| {}).await.unwrap();
    assert!(!outcome.tools_refused);
    let body = seen.recv().await.unwrap().json();
    assert!(body.get("tools").is_none());
    assert!(body["messages"][1]["content"].as_str().unwrap().starts_with("No notes matched"));
}

#[tokio::test]
async fn the_rerank_option_and_tool_are_offered_only_when_they_can_work() {
    let base = "http://127.0.0.1:9/v1";
    let plain = tools::specs(&ChatSettings::default(), &remote(base));
    assert!(!plain.iter().any(|s| s.name == "rerank_notes"));
    assert!(plain[0].parameters["properties"].get("rerank").is_none());

    let local = tools::specs(&ChatSettings { local_rerank: true, ..ChatSettings::default() }, &remote(base));
    assert!(local[0].parameters["properties"].get("rerank").is_some());

    let mut with_endpoint = remote(base);
    with_endpoint.rerank = Some((Endpoint::new(base, "bge").unwrap(), None));
    assert_eq!(tools::specs(&ChatSettings::default(), &with_endpoint).last().unwrap().name, "rerank_notes");
}

#[tokio::test]
async fn rerank_notes_sends_each_notes_title_and_body_and_hands_back_the_order() {
    let (rerank_base, mut rerank_seen) =
        fake(vec![json_answer("200 OK", r#"{"results":[{"index":1,"relevance_score":0.9},{"index":0,"relevance_score":0.2}]}"#)]).await;
    let (chat_base, mut chat_seen) = fake(vec![
        sse_answer(&[&call(
            "c1",
            "rerank_notes",
            json!({"query": "buzzards", "paths": ["kestrel.md", "field-log/2026-11-14.md", "kestrel.md", "nope.md"]}),
        )]),
        sse_answer(&[&text("Done.")]),
    ])
    .await;
    let mut remote = remote(&chat_base);
    remote.rerank = Some((Endpoint::new(&rerank_base, "bge-reranker-v2-m3").unwrap(), Some("rt".into())));
    let mut events = Vec::new();
    chat::run_turn(&folder(), &remote, &ChatSettings::default(), &mut Vec::new(), "rank them", |e| events.push(e)).await.unwrap();

    let sent = rerank_seen.recv().await.unwrap();
    assert_eq!(sent.header("authorization"), Some("Bearer rt"));
    let body = sent.json();
    assert_eq!(
        body["documents"],
        json!(["kestrel\nThe kestrel sat on the gatepost.", "2026-11-14\nWind from the east. Two buzzards over the plantation."]),
        "once each, unreadable paths left out, front matter dropped"
    );

    let _ = chat_seen.recv().await;
    let second = chat_seen.recv().await.unwrap().json();
    let result: Value = serde_json::from_str(second["messages"][3]["content"].as_str().unwrap()).unwrap();
    assert_eq!(result["ranked"][0]["path"], "field-log/2026-11-14.md");
    assert_eq!(result["ranked"][1]["path"], "kestrel.md");
    assert_eq!(result["unreadable"], json!(["nope.md"]));
    assert_eq!(events[0], ChatEvent::Working("ranking notes".into()));
    assert_eq!(events[1], ChatEvent::Step("ranked 2 notes for \u{201c}buzzards\u{201d}".into()));
}

#[tokio::test]
async fn a_rerank_endpoint_that_fails_still_lets_the_model_carry_on() {
    let (rerank_base, _r) = fake(vec![json_answer("500 Internal Server Error", r#"{"error":{"message":"model not loaded"}}"#)]).await;
    let (chat_base, mut chat_seen) = fake(vec![
        sse_answer(&[&call("c1", "rerank_notes", json!({"query": "q", "paths": ["kestrel.md"]}))]),
        sse_answer(&[&text("Without ranking, then.")]),
    ])
    .await;
    let mut remote = remote(&chat_base);
    remote.rerank = Some((Endpoint::new(&rerank_base, "bge").unwrap(), None));
    let outcome = chat::run_turn(&folder(), &remote, &ChatSettings::default(), &mut Vec::new(), "q", |_| {}).await.unwrap();
    assert_eq!(outcome.text, "Without ranking, then.");
    let _ = chat_seen.recv().await;
    let result: Value =
        serde_json::from_str(chat_seen.recv().await.unwrap().json()["messages"][3]["content"].as_str().unwrap()).unwrap();
    assert!(result["error"].as_str().unwrap().contains("model not loaded"));
    assert_eq!(result["paths"], json!(["kestrel.md"]));
}

#[tokio::test]
async fn list_folder_shows_one_level_and_says_when_a_folder_is_not_there() {
    let notes = folder();
    let remote = remote("http://127.0.0.1:9/v1");
    let settings = ChatSettings::default();
    let top = tools::run(&notes, &remote, &settings, "list_folder", "{}").await;
    let top: Value = serde_json::from_str(&top.result).unwrap();
    let paths: Vec<&str> = top["entries"].as_array().unwrap().iter().map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["field-log", "kestrel.md"]);

    let inside = tools::run(&notes, &remote, &settings, "list_folder", r#"{"path":"field-log/"}"#).await;
    assert!(inside.summary.contains("2 entries"));
    let missing = tools::run(&notes, &remote, &settings, "list_folder", r#"{"path":"owls"}"#).await;
    assert!(missing.result.contains("there is no folder owls"));
}

#[tokio::test]
async fn a_long_note_is_cut_and_says_so() {
    let long = "a".repeat(50);
    let notes = MemNotes::new(&[("long.md", long.as_str())]);
    let settings = ChatSettings { read_cap: 10, ..ChatSettings::default() };
    let ran = tools::run(&notes, &remote("http://127.0.0.1:9/v1"), &settings, "read_note", r#"{"path":"long.md"}"#).await;
    let result: Value = serde_json::from_str(&ran.result).unwrap();
    assert_eq!(result["text"].as_str().unwrap().len(), 10);
    assert_eq!(result["truncated"], true);
}

#[test]
fn events_reach_the_window_as_a_type_and_a_text() {
    assert_eq!(serde_json::to_value(ChatEvent::Step("read kestrel.md".into())).unwrap(), json!({"type": "step", "text": "read kestrel.md"}));
    assert_eq!(serde_json::to_value(ChatEvent::Text("Hi".into())).unwrap(), json!({"type": "text", "text": "Hi"}));
    assert_eq!(serde_json::to_value(ChatEvent::Notice("n".into())).unwrap()["type"], "notice");
    assert_eq!(serde_json::to_value(ChatEvent::Working("reading a.md".into())).unwrap()["type"], "working");
}

/// A search np answered only on the second try, without its reranker, tells the model so: an answer built on an
/// unranked list should not be presented as a ranked one.
#[tokio::test]
async fn a_search_that_fell_back_says_so_to_the_model_and_the_window() {
    struct Slow;
    impl Notes for Slow {
        async fn search(&self, _q: &str, _l: u8, _r: bool) -> Result<Found, String> {
            Ok(Found {
                hits: vec![Hit { path: "kestrel.md".into(), snippet: None, score: 0.4 }],
                reranked: false,
                note: Some("np did not answer search within 180 s; searched again without reranking".into()),
            })
        }
        fn read(&self, _rel: &str) -> Result<String, String> {
            Err("no".into())
        }
        fn list(&self) -> Result<Vec<(String, bool)>, String> {
            Ok(Vec::new())
        }
        fn name(&self) -> String {
            "Birds".into()
        }
    }
    let settings = ChatSettings { local_rerank: true, ..ChatSettings::default() };
    let ran = tools::run(&Slow, &remote("http://127.0.0.1:9/v1"), &settings, "search_notes", r#"{"query":"kestrel","rerank":true}"#).await;
    let result: Value = serde_json::from_str(&ran.result).unwrap();
    assert_eq!(result["reranked"], false);
    assert!(result["note"].as_str().unwrap().contains("without reranking"));
    assert_eq!(ran.summary, "searched \u{201c}kestrel\u{201d} · 1 note · without reranking");
}

#[test]
fn every_tool_has_a_line_while_it_runs() {
    assert_eq!(tools::working_line("search_notes", r#"{"query":"owls"}"#), "searching \u{201c}owls\u{201d}");
    assert_eq!(tools::working_line("read_note", r#"{"path":"a.md"}"#), "reading a.md");
    assert_eq!(tools::working_line("list_folder", "{}"), "listing the top folder");
    assert_eq!(tools::working_line("list_folder", "not json"), "listing the top folder");
    assert_eq!(tools::working_line("rerank_notes", "{}"), "ranking notes");
}

/// A folder whose notes changed at known moments, and whose np keeps tasks and reports on its index.
struct Dated;

/// 2026-12-04 12:00 UTC.
const NOON: i64 = 1_796_385_600_000;
const HOUR: i64 = 3_600_000;

impl Notes for Dated {
    async fn search(&self, _q: &str, _l: u8, _r: bool) -> Result<Found, String> {
        Ok(Found { hits: Vec::new(), reranked: false, note: None })
    }
    fn read(&self, rel: &str) -> Result<String, String> {
        match rel {
            "long.md" => Ok("# Long\n\nOne two three.\n\n## Later\n".to_string()),
            _ => Err(format!("{rel} is not a note in this folder")),
        }
    }
    fn list(&self) -> Result<Vec<(String, bool)>, String> {
        Ok(Vec::new())
    }
    fn name(&self) -> String {
        "Birds".into()
    }
    fn changed(&self) -> Result<Vec<(String, i64)>, String> {
        Ok(vec![
            ("old.md".into(), NOON - 30 * 24 * HOUR),
            ("long.md".into(), NOON - 2 * HOUR),
            ("yesterday.md".into(), NOON - 20 * HOUR),
        ])
    }
    async fn index_status(&self) -> Result<Value, String> {
        Ok(json!({ "notes": 3, "embedded": 2, "keywordOnly": 1, "notYetIndexed": 0 }))
    }
    async fn open_tasks(&self, filter: TaskFilter) -> Result<Value, String> {
        Ok(json!({ "tasks": [{ "path": "long.md", "line": 3, "text": "Order toner", "date": "2026-12-03" }],
                   "total": 1, "filter": { "folder": filter.folder, "limit": filter.limit } }))
    }
}

fn dated_settings() -> ChatSettings {
    ChatSettings {
        now_ms: Some(NOON),
        local_time: LocalTime { offset_minutes: 60, zone: "Europe/Berlin".into() },
        tasks: true,
        ..ChatSettings::default()
    }
}

async fn run_local(name: &str, args: &str) -> (Value, String) {
    let ran = tools::run(&Dated, &remote("http://127.0.0.1:9/v1"), &dated_settings(), name, args).await;
    (serde_json::from_str(&ran.result).unwrap(), ran.summary)
}

#[tokio::test]
async fn the_model_can_ask_what_time_it_is_where_the_person_is() {
    let (now, summary) = run_local("current_time", "{}").await;
    assert_eq!(now["date"], "2026-12-04");
    assert_eq!(now["time"], "13:00", "noon UTC is one o'clock in Berlin");
    assert_eq!(now["weekday"], "Friday");
    assert_eq!(now["timeZone"], "Europe/Berlin");
    assert_eq!(summary, "checked the time · Friday 2026-12-04");
}

#[tokio::test]
async fn recent_notes_are_newest_first_and_limited_to_the_days_asked() {
    let (week, summary) = run_local("recent_notes", "{}").await;
    assert_eq!(week["notes"], json!([
        { "path": "long.md", "changed": "2026-12-04 11:00" },
        { "path": "yesterday.md", "changed": "2026-12-03 17:00" }
    ]));
    assert_eq!(summary, "looked for notes changed in 7 days · 2 found");
    let (one, _) = run_local("recent_notes", r#"{"days":1,"limit":1}"#).await;
    assert_eq!(one["notes"].as_array().unwrap().len(), 1);
    assert_eq!(one["more"], 1, "the model hears that there were more");
}

#[tokio::test]
async fn a_note_can_be_sized_up_without_being_read() {
    let (facts, summary) = run_local("note_info", r#"{"path":"long.md"}"#).await;
    assert_eq!(facts["headings"], json!(["# Long", "## Later"]));
    assert_eq!(facts["changed"], "2026-12-04 11:00");
    assert!(facts.get("text").is_none(), "the point is not to hand over the text");
    assert_eq!(summary, "looked at long.md · 7 words");
    let (missing, _) = run_local("note_info", r#"{"path":"nope.md"}"#).await;
    assert!(missing["error"].as_str().unwrap().contains("not a note"));
}

#[tokio::test]
async fn the_index_and_the_tasks_come_from_the_folder() {
    let (status, summary) = run_local("index_status", "{}").await;
    assert_eq!(status["keywordOnly"], 1);
    assert_eq!(summary, "checked the index · 2 of 3 notes found by meaning");
    let (tasks, summary) = run_local("open_tasks", r#"{"folder":"daily"}"#).await;
    assert_eq!(tasks["tasks"][0]["text"], "Order toner");
    assert_eq!(tasks["filter"], json!({ "folder": "daily", "limit": 30 }), "the default limit is applied before np is asked");
    assert_eq!(summary, "listed 1 open task");
}

#[tokio::test]
async fn tasks_are_neither_offered_nor_run_where_np_keeps_none() {
    let settings = ChatSettings { tasks: false, ..dated_settings() };
    let names: Vec<&str> = tools::specs(&settings, &remote("http://127.0.0.1:9/v1")).iter().map(|s| s.name).collect();
    assert!(!names.contains(&"open_tasks"), "{names:?}");
    let ran = tools::run(&Dated, &remote("http://127.0.0.1:9/v1"), &settings, "open_tasks", "{}").await;
    assert!(ran.result.contains("no such tool"));
    let names: Vec<&str> = tools::specs(&dated_settings(), &remote("http://127.0.0.1:9/v1")).iter().map(|s| s.name).collect();
    assert!(names.contains(&"open_tasks"));
}

#[tokio::test]
async fn a_folder_that_cannot_answer_says_so_rather_than_inventing_numbers() {
    let ran = tools::run(&folder(), &remote("http://127.0.0.1:9/v1"), &ChatSettings::default(), "index_status", "{}").await;
    assert!(ran.result.contains("cannot report on its index"), "{}", ran.result);
}

// ---- Writing: the model changes notes only when the person allows it. ----

/// A folder the model may write into, held in memory.
struct Desk(Mutex<BTreeMap<String, String>>);

impl Desk {
    fn new(notes: &[(&str, &str)]) -> Self {
        Self(Mutex::new(notes.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect()))
    }
    fn get(&self, rel: &str) -> Option<String> {
        self.0.lock().unwrap().get(rel).cloned()
    }
}

impl Notes for Desk {
    async fn search(&self, _query: &str, _limit: u8, rerank: bool) -> Result<Found, String> {
        Ok(Found { hits: Vec::new(), reranked: rerank, note: None })
    }
    fn read(&self, rel: &str) -> Result<String, String> {
        self.get(rel).ok_or_else(|| format!("{rel} is not a note in this folder"))
    }
    fn list(&self) -> Result<Vec<(String, bool)>, String> {
        Ok(self.0.lock().unwrap().keys().map(|k| (k.clone(), false)).collect())
    }
    fn name(&self) -> String {
        "Desk".to_string()
    }
    fn exists(&self, rel: &str) -> Result<bool, String> {
        Ok(self.0.lock().unwrap().contains_key(rel))
    }
    fn write(&self, rel: &str, text: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(rel.to_string(), text.to_string());
        Ok(())
    }
}

/// The person, answering every question the same way and counting them.
struct Person {
    allow: bool,
    asked: Mutex<u64>,
}

impl Approvals for Person {
    fn ask(&self) -> (u64, Pin<Box<dyn Future<Output = bool> + Send>>) {
        let mut asked = self.asked.lock().unwrap();
        *asked += 1;
        let allow = self.allow;
        (*asked, Box::pin(async move { allow }))
    }
}

fn asking() -> ChatSettings {
    ChatSettings { writes: WritePolicy::Ask, ..ChatSettings::default() }
}

#[tokio::test]
async fn the_model_creates_and_edits_notes_once_the_person_allows_each_change() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&call("c1", "create_note", json!({"path": "ideas/garden", "text": "# Garden\nTomatoes."}))]),
        sse_answer(&[&call("c2", "edit_note", json!({"path": "kestrel.md", "find": "gatepost", "replace": "fence"}))]),
        sse_answer(&[&text("Done: `ideas/garden.md`.")]),
    ])
    .await;
    let desk = Desk::new(&[("kestrel.md", "The kestrel sat on the gatepost.\n")]);
    let person = Person { allow: true, asked: Mutex::new(0) };
    let mut events = Vec::new();
    let outcome = chat::run_turn_with(&desk, &remote(&base), &asking(), &mut Vec::new(), "Sort my notes", &person, |e| events.push(e))
        .await
        .unwrap();

    assert_eq!(desk.get("ideas/garden.md").as_deref(), Some("# Garden\nTomatoes.\n"), "a name without .md gets it");
    assert_eq!(desk.get("kestrel.md").as_deref(), Some("The kestrel sat on the fence.\n"));
    assert_eq!(outcome.changed, ["ideas/garden.md", "kestrel.md"]);
    assert_eq!(*person.asked.lock().unwrap(), 2, "one question per change");
    let approval = events.iter().find_map(|e| match e {
        ChatEvent::Approval(request) => Some(request.clone()),
        _ => None,
    });
    let approval = approval.expect("the person was shown the change");
    assert_eq!((approval.action, approval.summary.as_str()), ("create", "create ideas/garden.md"));
    assert!(events.contains(&ChatEvent::Changed("kestrel.md".into())), "the window hears what changed");
    assert!(events.contains(&ChatEvent::Step("edited kestrel.md".into())));

    let first = seen.recv().await.unwrap().json();
    let names = tool_names(&first);
    for tool in ["create_note", "append_to_note", "edit_note", "write_note"] {
        assert!(names.contains(&tool.to_string()), "{tool} is offered when changes are allowed: {names:?}");
    }
    assert!(first["messages"][0]["content"].as_str().unwrap().contains("leave the source note as it is"));
}

#[tokio::test]
async fn a_declined_change_writes_nothing_and_the_model_is_told() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&call("c1", "append_to_note", json!({"path": "kestrel.md", "text": "More."}))]),
        sse_answer(&[&text("Left it alone.")]),
    ])
    .await;
    let desk = Desk::new(&[("kestrel.md", "The kestrel.")]);
    let person = Person { allow: false, asked: Mutex::new(0) };
    let mut events = Vec::new();
    let outcome = chat::run_turn_with(&desk, &remote(&base), &asking(), &mut Vec::new(), "Add more", &person, |e| events.push(e))
        .await
        .unwrap();

    assert_eq!(desk.get("kestrel.md").as_deref(), Some("The kestrel."));
    assert!(outcome.changed.is_empty());
    assert!(events.contains(&ChatEvent::Step("not allowed: add to kestrel.md".into())));
    let _ = seen.recv().await.unwrap();
    let second = seen.recv().await.unwrap().json();
    assert!(second["messages"][3]["content"].as_str().unwrap().contains("declined"));
}

#[tokio::test]
async fn reading_only_offers_no_writing_tools_and_refuses_them_if_called() {
    let settings = ChatSettings::default();
    let names: Vec<&str> = tools::specs(&settings, &remote("http://127.0.0.1:9/v1")).iter().map(|s| s.name).collect();
    assert!(!names.iter().any(|n| tools::is_write(n)), "{names:?}");
    let desk = Desk::new(&[]);
    let ran = tools::run(&desk, &remote("http://127.0.0.1:9/v1"), &settings, "create_note", r#"{"path":"a.md","text":"x"}"#).await;
    assert!(ran.result.contains("no such tool"));
    assert_eq!(desk.get("a.md"), None);
}

#[test]
fn a_change_that_cannot_work_is_refused_before_anyone_is_asked() {
    let desk = Desk::new(&[("a.md", "one two one\n"), ("win.md", "first line\r\nsecond line\r\n")]);
    let refusal = |name: &str, args: Value| tools::plan_write(&desk, name, &args.to_string()).unwrap_err().result;

    assert!(refusal("create_note", json!({"path": "a.md", "text": "x"})).contains("already a note"));
    assert!(refusal("edit_note", json!({"path": "a.md", "find": "one", "replace": "1"})).contains("appears 2 times"));
    assert!(refusal("edit_note", json!({"path": "a.md", "find": "three", "replace": "3"})).contains("not in a.md"));
    assert!(refusal("append_to_note", json!({"path": "missing.md", "text": "x"})).contains("use create_note"));
    assert!(refusal("create_note", json!({"path": "../outside.md", "text": "x"})).contains("not a path inside"));
    assert!(refusal("create_note", json!({"path": "photo.png", "text": "x"})).contains("only Markdown"));

    let crlf = tools::plan_write(&desk, "edit_note", &json!({"path": "win.md", "find": "first line\nsecond", "replace": "1st\n2nd"}).to_string()).unwrap();
    assert_eq!(crlf.text, "1st\r\n2nd line\r\n", "a passage copied with \\n still matches a note written with \\r\\n");

    let appended = tools::plan_write(&desk, "append_to_note", &json!({"path": "a.md", "text": "three"}).to_string()).unwrap();
    assert_eq!(appended.text, "one two one\n\nthree\n");
    let rewrite = tools::plan_write(&desk, "write_note", &json!({"path": "new.md", "text": "fresh"}).to_string()).unwrap();
    assert_eq!(rewrite.action, "create", "rewriting a note that is not there creates it");
}

#[tokio::test]
async fn a_long_note_is_read_in_parts() {
    let notes = MemNotes::new(&[("long.md", "abcdefghijklmnopqrstuvwxy")]);
    let settings = ChatSettings { read_cap: 10, ..ChatSettings::default() };
    let remote = remote("http://127.0.0.1:9/v1");
    let part = |args: &'static str| {
        let (notes, settings, remote) = (&notes, &settings, &remote);
        async move {
            let ran = tools::run(notes, remote, settings, "read_note", args).await;
            (serde_json::from_str::<Value>(&ran.result).unwrap(), ran.summary)
        }
    };
    let (first, summary) = part(r#"{"path":"long.md"}"#).await;
    assert_eq!((first["text"].as_str(), first["next_offset"].as_u64()), (Some("abcdefghij"), Some(10)));
    assert_eq!(first["total_characters"], 25);
    assert_eq!(summary, "read long.md · characters 1–10 of 25");
    let (last, _) = part(r#"{"path":"long.md","offset":20}"#).await;
    assert_eq!(last["text"], "uvwxy");
    assert!(last.get("truncated").is_none());
    let (beyond, _) = part(r#"{"path":"long.md","offset":25}"#).await;
    assert!(beyond["error"].as_str().unwrap().contains("nothing at offset 25"));
}

#[test]
fn an_approval_reaches_the_window_with_what_would_change() {
    let request = ApprovalRequest {
        id: 3,
        action: "edit",
        path: "a.md".into(),
        summary: "edit a.md".into(),
        removed: Some("old".into()),
        added: "new".into(),
    };
    assert_eq!(
        serde_json::to_value(ChatEvent::Approval(request)).unwrap(),
        json!({"type": "approval", "text": {"id": 3, "action": "edit", "path": "a.md", "summary": "edit a.md", "removed": "old", "added": "new"}})
    );
    assert_eq!(serde_json::to_value(ChatEvent::Changed("a.md".into())).unwrap(), json!({"type": "changed", "text": "a.md"}));
}

/// Somebody typing in the notes while the approval card is open: each question changes a note before it is answered.
struct TypingMeanwhile<'a> {
    desk: &'a Desk,
    asked: Mutex<u64>,
}

impl Approvals for TypingMeanwhile<'_> {
    fn ask(&self) -> (u64, Pin<Box<dyn Future<Output = bool> + Send>>) {
        let mut asked = self.asked.lock().unwrap();
        *asked += 1;
        let (rel, typed) = if *asked == 1 { ("a.md", "one\nmine\n") } else { ("c.md", "typed by me\n") };
        self.desk.0.lock().unwrap().insert(rel.to_string(), typed.to_string());
        (*asked, Box::pin(async { true }))
    }
}

#[tokio::test]
async fn an_allowed_change_never_overwrites_what_was_typed_while_the_person_was_asked() {
    let (base, _seen) = fake(vec![
        sse_answer(&[&call("c1", "append_to_note", json!({"path": "a.md", "text": "two"}))]),
        sse_answer(&[&call("c2", "write_note", json!({"path": "c.md", "text": "rewritten"}))]),
        sse_answer(&[&text("Done.")]),
    ])
    .await;
    let desk = Desk::new(&[("a.md", "one\n"), ("c.md", "old\n")]);
    let person = TypingMeanwhile { desk: &desk, asked: Mutex::new(0) };
    let mut events = Vec::new();
    let outcome = chat::run_turn_with(&desk, &remote(&base), &asking(), &mut Vec::new(), "go", &person, |e| events.push(e)).await.unwrap();

    assert_eq!(desk.get("a.md").as_deref(), Some("one\nmine\n\ntwo\n"), "the addition lands after what was typed");
    assert_eq!(desk.get("c.md").as_deref(), Some("typed by me\n"), "a rewrite of a note that changed is not written");
    assert_eq!(outcome.changed, ["a.md"]);
    assert!(events.iter().any(|e| matches!(e, ChatEvent::Step(s) if s.contains("changed while the person was being asked"))), "{events:?}");
}
