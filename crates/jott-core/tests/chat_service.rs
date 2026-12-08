//! The chat service the window talks to: settings that survive a restart, tokens that never reach the settings
//! file, the per-folder question before note text leaves, one conversation per folder, and Stop.

mod llm_fake;

use jott_core::chat::{ChatEvent, ChatService, ChatSettingsDto, Found, Here, Hit, Notes, Place, WritePolicy};
use jott_core::llm::{MemorySecrets, SecretStore, Slot};
use llm_fake::{fake, json_answer, sse_answer, PAUSE};
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};

struct OneNote;

impl Notes for OneNote {
    async fn search(&self, _query: &str, _limit: u8, rerank: bool) -> Result<Found, String> {
        Ok(Found { hits: vec![Hit { path: "kestrel.md".into(), snippet: None, score: 1.0 }], reranked: rerank, note: None })
    }
    fn read(&self, rel: &str) -> Result<String, String> {
        (rel == "kestrel.md").then(|| "The kestrel sat on the gatepost.".to_string()).ok_or_else(|| "no".to_string())
    }
    fn list(&self) -> Result<Vec<(String, bool)>, String> {
        Ok(vec![("kestrel.md".into(), false)])
    }
    fn name(&self) -> String {
        "Birds".into()
    }
}

fn settings(base: &str) -> ChatSettingsDto {
    ChatSettingsDto {
        base_url: base.to_string(),
        model: "qwen3".into(),
        use_tools: true,
        notes_per_search: 8,
        rerank_base_url: String::new(),
        rerank_model: String::new(),
        ..ChatSettingsDto::default()
    }
}

fn text(words: &str) -> String {
    json!({"choices":[{"delta":{"content":words},"finish_reason":"stop"}]}).to_string()
}

fn service(data: &Path) -> (Arc<ChatService>, Arc<MemorySecrets>) {
    let secrets = Arc::new(MemorySecrets::default());
    (Arc::new(ChatService::open(data, secrets.clone())), secrets)
}

#[test]
fn settings_survive_a_restart_and_the_token_never_reaches_the_file() {
    let data = tempfile::tempdir().unwrap();
    let (chat, secrets) = service(data.path());
    assert!(!chat.status().ready);

    let status = chat.save_settings(settings("http://gpu-box:8000/v1/")).unwrap();
    assert!(status.ready);
    assert_eq!(status.settings.base_url, "http://gpu-box:8000/v1", "saved without the trailing slash");
    let status = chat.set_token(Slot::Chat, Some(" sk-secret ")).unwrap();
    assert!(status.chat_token_saved);
    assert_eq!(secrets.get(Slot::Chat).unwrap().as_deref(), Some("sk-secret"));

    let file = std::fs::read_to_string(data.path().join("chat.json")).unwrap();
    assert!(!file.contains("sk-secret"), "the token stays in the credential store");

    let again = ChatService::open(data.path(), secrets.clone());
    assert_eq!(again.status().settings.model, "qwen3");
    assert!(again.status().chat_token_saved);

    let status = again.set_token(Slot::Chat, Some("  ")).unwrap();
    assert!(!status.chat_token_saved, "a blank token removes the saved one");
}

#[test]
fn a_mistyped_address_is_refused_when_it_is_saved() {
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    let failure = chat.save_settings(settings("gpu-box:8000")).unwrap_err();
    assert_eq!(failure.kind, "badAddress");
    let mut bad_rerank = settings("http://ok:1/v1");
    bad_rerank.rerank_base_url = "ftp://x".into();
    assert_eq!(chat.save_settings(bad_rerank).unwrap_err().kind, "badAddress");
    assert!(!data.path().join("chat.json").exists(), "nothing was written");
}

#[test]
fn a_settings_file_that_cannot_be_read_starts_from_the_defaults() {
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join("chat.json"), "{ not json").unwrap();
    let (chat, _) = service(data.path());
    let status = chat.status();
    assert!(!status.ready);
    assert!(status.settings.use_tools);
    assert_eq!(status.settings.notes_per_search, 8);
}

#[tokio::test]
async fn nothing_is_sent_until_the_folder_allows_every_server_that_would_read_its_notes() {
    let (base, mut seen) = fake(vec![sse_answer(&[&text("Hello.")])]).await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    let vault = data.path().join("Birds");

    let failure = chat.send_with(OneNote, &vault, Here::default(), "hi".into(), |_| {}).await.unwrap_err();
    assert_eq!(failure.kind, "notConfigured");

    let mut both = settings(&base);
    both.rerank_base_url = "http://10.0.0.7:8080".into();
    both.rerank_model = "bge".into();
    chat.save_settings(both).unwrap();
    let failure = chat.send_with(OneNote, &vault, Here::default(), "hi".into(), |_| {}).await.unwrap_err();
    assert_eq!(failure.kind, "consentNeeded");
    let hosts: Vec<(&str, Place, &str)> = failure.hosts.iter().map(|h| (h.host.as_str(), h.place, h.role)).collect();
    assert_eq!(hosts, [(&base[7..base.len() - 3], Place::ThisComputer, "chat"), ("10.0.0.7:8080", Place::Network, "rerank")]);

    let all: Vec<String> = failure.hosts.iter().map(|h| h.host.clone()).collect();
    chat.allow(&vault, &all).unwrap();
    let turn = chat.send_with(OneNote, &vault, Here::default(), "hi".into(), |_| {}).await.unwrap();
    assert_eq!(turn.text, "Hello.");
    assert!(seen.recv().await.is_some());

    // The answer belongs to that folder: another one is asked again, and so is this one after a restart only if it
    // was never allowed.
    assert_eq!(chat.hosts_to_allow(&data.path().join("Other")).len(), 2);
    let (restarted, _) = service(data.path());
    assert!(restarted.hosts_to_allow(&vault).is_empty(), "the answer was saved");
}

#[tokio::test]
async fn one_conversation_per_folder_and_new_chat_starts_over() {
    let (base, mut seen) = fake(vec![
        sse_answer(&[&text("One.")]),
        sse_answer(&[&text("Two.")]),
        sse_answer(&[&text("Three.")]),
        sse_answer(&[&text("Four.")]),
    ])
    .await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    chat.save_settings(settings(&base)).unwrap();
    let (a, b) = (data.path().join("A"), data.path().join("B"));
    let host = base[7..base.len() - 3].to_string();
    chat.allow(&a, std::slice::from_ref(&host)).unwrap();
    chat.allow(&b, std::slice::from_ref(&host)).unwrap();

    let count = |body: serde_json::Value| body["messages"].as_array().unwrap().len();
    chat.send_with(OneNote, &a, Here::default(), "first".into(), |_| {}).await.unwrap();
    assert_eq!(count(seen.recv().await.unwrap().json()), 2, "system and question");
    chat.send_with(OneNote, &a, Here::default(), "second".into(), |_| {}).await.unwrap();
    assert_eq!(count(seen.recv().await.unwrap().json()), 4, "the first exchange came along");
    chat.send_with(OneNote, &b, Here::default(), "elsewhere".into(), |_| {}).await.unwrap();
    assert_eq!(count(seen.recv().await.unwrap().json()), 2, "another folder starts its own conversation");
    chat.reset();
    chat.send_with(OneNote, &b, Here::default(), "again".into(), |_| {}).await.unwrap();
    assert_eq!(count(seen.recv().await.unwrap().json()), 2, "New chat forgets what was said");
}

#[tokio::test]
async fn stop_ends_the_answer_and_the_question_is_not_kept() {
    let mut slow = sse_answer(&[r#"{"choices":[{"delta":{"content":"The kes"}}]}"#]);
    slow.push(PAUSE.to_string());
    let (base, mut seen) = fake(vec![slow, sse_answer(&[&text("Fresh.")])]).await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    chat.save_settings(settings(&base)).unwrap();
    let vault = data.path().join("Birds");
    chat.allow(&vault, &[base[7..base.len() - 3].to_string()]).unwrap();

    let (first_text, got_text) = tokio::sync::oneshot::channel::<()>();
    let first_text = Mutex::new(Some(first_text));
    let running = {
        let chat = chat.clone();
        let vault = vault.clone();
        tokio::spawn(async move {
            chat.send_with(OneNote, &vault, Here::default(), "slow one".into(), move |e| {
                if matches!(e, ChatEvent::Text(_)) {
                    if let Some(tx) = first_text.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                }
            })
            .await
        })
    };
    got_text.await.unwrap();
    let busy = chat.send_with(OneNote, &vault, Here::default(), "meanwhile".into(), |_| {}).await.unwrap_err();
    assert_eq!(busy.kind, "busy");
    assert!(chat.stop());
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(2), running).await.expect("Stop is quick").unwrap();
    assert_eq!(stopped.unwrap_err().kind, "stopped");
    assert!(!chat.stop(), "nothing left to stop");

    chat.send_with(OneNote, &vault, Here::default(), "next".into(), |_| {}).await.unwrap();
    let _ = seen.recv().await;
    let next = seen.recv().await.unwrap().json();
    let sent: Vec<&str> = next["messages"].as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap_or("")).collect();
    assert_eq!(sent.len(), 2, "the stopped question is not part of the conversation: {sent:?}");
    assert_eq!(sent[1], "next");
}

#[tokio::test]
async fn a_model_that_refused_tools_is_not_offered_them_again_until_the_settings_change() {
    let (base, mut seen) = fake(vec![
        json_answer("400 Bad Request", r#"{"error":{"message":"model does not support tools"}}"#),
        sse_answer(&[&text("From the notes.")]),
        sse_answer(&[&text("Again from the notes.")]),
        sse_answer(&[&text("With tools again.")]),
    ])
    .await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    chat.save_settings(settings(&base)).unwrap();
    let vault = data.path().join("Birds");
    chat.allow(&vault, &[base[7..base.len() - 3].to_string()]).unwrap();

    let first = chat.send_with(OneNote, &vault, Here::default(), "one".into(), |_| {}).await.unwrap();
    assert!(first.tools_refused);
    assert_eq!(first.used, vec!["kestrel.md"]);
    let _ = seen.recv().await;
    let _ = seen.recv().await;
    chat.send_with(OneNote, &vault, Here::default(), "two".into(), |_| {}).await.unwrap();
    assert!(seen.recv().await.unwrap().json().get("tools").is_none(), "no second refusal to sit through");

    chat.save_settings(settings(&base)).unwrap();
    chat.send_with(OneNote, &vault, Here::default(), "three".into(), |_| {}).await.unwrap();
    assert!(seen.recv().await.unwrap().json().get("tools").is_some());
}

#[tokio::test]
async fn testing_a_server_uses_the_saved_token_unless_another_is_given() {
    let (base, mut seen) = fake(vec![
        json_answer("200 OK", r#"{"data":[{"id":"qwen3"}]}"#),
        json_answer("200 OK", r#"{"data":[{"id":"qwen3"}]}"#),
        json_answer("200 OK", r#"{"results":[{"index":0,"relevance_score":0.5}]}"#),
    ])
    .await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    chat.set_token(Slot::Chat, Some("saved")).unwrap();

    assert_eq!(chat.test(Slot::Chat, &base, "", None).await.unwrap(), vec!["qwen3"]);
    assert_eq!(seen.recv().await.unwrap().header("authorization"), Some("Bearer saved"));
    chat.test(Slot::Chat, &base, "", Some("typed")).await.unwrap();
    assert_eq!(seen.recv().await.unwrap().header("authorization"), Some("Bearer typed"));

    assert!(chat.test(Slot::Rerank, &base, "bge", None).await.unwrap().is_empty());
    let probe = seen.recv().await.unwrap();
    assert_eq!(probe.line, "POST /v1/rerank HTTP/1.1");
    assert_eq!(probe.header("authorization"), None, "no rerank token was saved");
}

/// A folder that records what was written into it.
#[derive(Clone, Default)]
struct Written(Arc<Mutex<Vec<(String, String)>>>);

impl Notes for Written {
    async fn search(&self, _query: &str, _limit: u8, rerank: bool) -> Result<Found, String> {
        Ok(Found { hits: Vec::new(), reranked: rerank, note: None })
    }
    fn read(&self, _rel: &str) -> Result<String, String> {
        Err("no".into())
    }
    fn list(&self) -> Result<Vec<(String, bool)>, String> {
        Ok(Vec::new())
    }
    fn name(&self) -> String {
        "Desk".into()
    }
    fn exists(&self, _rel: &str) -> Result<bool, String> {
        Ok(false)
    }
    fn write(&self, rel: &str, text: &str) -> Result<(), String> {
        self.0.lock().unwrap().push((rel.to_string(), text.to_string()));
        Ok(())
    }
}

#[tokio::test]
async fn a_change_waits_for_the_persons_answer_and_allow_all_lasts_until_new_chat() {
    let create = |id: &str, path: &str| {
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"create_note","arguments":json!({"path": path, "text": "x"}).to_string()}}]},"finish_reason":"tool_calls"}]}).to_string()
    };
    let (base, _seen) = fake(vec![
        sse_answer(&[&create("c1", "one.md")]),
        sse_answer(&[&create("c2", "two.md")]),
        sse_answer(&[&text("Both made.")]),
    ])
    .await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    let saved = chat.save_settings(settings(&base)).unwrap();
    assert_eq!(saved.settings.writes, WritePolicy::Ask, "changes are asked about unless the person says otherwise");
    let vault = data.path().join("Desk");
    chat.allow(&vault, &[base[7..base.len() - 3].to_string()]).unwrap();

    let written = Written::default();
    let (ids_tx, mut ids) = tokio::sync::mpsc::unbounded_channel();
    let turn = {
        let (chat, vault, written) = (chat.clone(), vault.clone(), written.clone());
        tokio::spawn(async move {
            chat.send_with(written, &vault, Here::default(), "make two notes".into(), move |e| {
                if let ChatEvent::Approval(request) = e {
                    let _ = ids_tx.send(request.id);
                }
            })
            .await
        })
    };
    let first = ids.recv().await.unwrap();
    assert!(written.0.lock().unwrap().is_empty(), "nothing is written while the question is open");
    assert!(!chat.approve(first + 100, true, false), "an answer to no question changes nothing");
    assert!(chat.approve(first, true, true), "allow this one and every later one");
    let done = turn.await.unwrap().unwrap();
    assert_eq!(done.changed, ["one.md", "two.md"]);
    assert!(ids.try_recv().is_err(), "after allow-all the second change was not asked about");
    assert_eq!(written.0.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn converting_to_okf_sends_one_note_and_jott_finishes_what_a_small_model_leaves_out() {
    let answer = "```markdown\n---\ntype: Meeting Notes\ntitle: Call\n---\n# Call\nSee [[Data Platform]].\n```";
    let cut = json!({"choices":[{"delta":{"content":"---\ntype: Idea\n---\nHalf"},"finish_reason":"length"}]}).to_string();
    let (base, mut seen) = fake(vec![sse_answer(&[&text(answer)]), sse_answer(&[&cut])]).await;
    let data = tempfile::tempdir().unwrap();
    let (chat, _) = service(data.path());
    assert_eq!(chat.convert_okf("call.md", "x", &[], 0).await.unwrap_err().kind, "notConfigured");
    chat.save_settings(settings(&base)).unwrap();

    let original = "---\nx-mine: kept\n---\nCall\nSee [[Data Platform]].\n";
    let files = vec!["projects/Data Platform.md".to_string()];
    let draft = chat.convert_okf("call.md", original, &files, 1_796_427_000_000).await.unwrap();
    assert_eq!(
        draft.text,
        "---\ntype: Meeting Notes\ntitle: Call\nx-mine: kept\ngenerated: { by: \"jott/qwen3\", at: \"2026-12-04T23:30:00Z\" }\n---\n\n# Call\nSee [Data Platform](projects/Data%20Platform.md).\n"
    );
    assert!(!draft.cut);
    assert_eq!(draft.check, jott_core::chat::okf::Check::default(), "a clean draft has nothing to fix");
    let sent = seen.recv().await.unwrap().json();
    assert_eq!(sent["messages"].as_array().unwrap().len(), 2, "one instruction, one note");
    assert!(sent.get("tools").is_none(), "a conversion offers no tools");
    assert!(sent["messages"][1]["content"].as_str().unwrap().contains(original));

    let half = chat.convert_okf("idea.md", "An idea", &[], 0).await.unwrap();
    assert!(half.cut, "an answer the server cut short says so");
}
