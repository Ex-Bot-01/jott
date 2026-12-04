//! The embedding server through a whole session (np 0.10.0's `openai-compatible` provider): what a folder that was
//! not allowed does and does not send, what changes once it is allowed, and the door that points np at the server.
//!
//! np is the stand-in with `record_env` on, so every request it records also says what the child that received it
//! was told in `NP_EMBED_BASE_URL` and `NP_EMBED_API_KEY`.

mod common;

use common::repo_root;
use jott_core::embed_server::{EmbedServer, EmbedServerSettings};
use jott_core::ingest::queue::IngestEvent;
use jott_core::ipc::{ErrorKind, VaultSession};
use jott_core::llm::MemorySecrets;
use jott_core::np::resolve::NpSource;
use jott_core::np::{NpFeatures, NpInfo};
use jott_core::vault::stamps::Stamps;
use jott_core::vault::store::Consent;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// The scenario file and the process environment are shared by every test here.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const BASE: &str = "http://box.lan:8080/v1";

const SCAN_REPORT: &str = r#"{"added": 1, "modified": 0, "moved": 0, "removed": 0, "unchanged": 0,
    "skipped": [], "notes": 1, "unresolved_links": 0, "unresolved_targets": [],
    "index_files": ["INDEX.md"], "elapsed_ms": 7, "upgrade_orphans": null, "merged_notes": null,
    "recorded_upgrade_orphans": null, "recorded_merged_notes": null, "unindexable": null}"#;

const EMBED_REPORT: &str = r#"{"model": "endpoint-m-0123456789ab", "chunks_seen": 1, "current": 1, "embedded": 1,
    "refused_budget": 0, "busy_gap": 0, "errors": 0, "images_seen": 0, "images_embedded": 0,
    "images_refused": 0, "images_pruned": 0, "images_unchecked": 0, "images_sweep_ran": true,
    "image_refusals": [], "verification": "self-consistent, not verified", "offline": false,
    "outcome": "current"}"#;

const SEARCH_REPLY: &str = r#"{"hits": [], "mode": "keyword", "vectors": true,
     "offline": false, "fetched": null, "note": null, "reason": null}"#;

fn info(version: &str) -> NpInfo {
    NpInfo {
        version: version.into(),
        protocol: 1,
        methods: ["initialize", "search", "scan", "embed", "models.list", "embeddings.enable", "status.get", "shutdown"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        features: NpFeatures { local_model: false, fetch: true, vision: false },
        data_dir: "/fake/data".into(),
        progress: true,
    }
}

struct Harness {
    data: tempfile::TempDir,
    vault: tempfile::TempDir,
    calls: tempfile::TempDir,
}

impl Harness {
    /// A vault with one note, np's config naming the server as its provider, and the stand-in recording.
    fn new(replies: Value) -> Harness {
        let h = Harness {
            data: tempfile::tempdir().unwrap(),
            vault: tempfile::tempdir().unwrap(),
            calls: tempfile::tempdir().unwrap(),
        };
        std::fs::write(h.vault.path().join("a.md"), "# A\n").unwrap();
        std::fs::write(
            h.np_config(),
            "[embeddings]\nprovider = \"openai-compatible\"\nmodel = \"m\"\ndim = 4\n[models]\nauto_fetch = false\n",
        )
        .unwrap();
        let record = h.calls.path().join("calls.ndjson");
        std::fs::write(&record, "").unwrap();
        let scenario = json!({"record": record.display().to_string(), "record_env": true, "replies": replies});
        std::fs::write(h.calls.path().join("scenario.json"), scenario.to_string()).unwrap();
        std::env::set_var("FAKE_NP_SCENARIO", h.calls.path().join("scenario.json"));
        h
    }

    fn np_config(&self) -> std::path::PathBuf {
        self.data.path().join("np-config.toml")
    }

    fn server(&self) -> Arc<EmbedServer> {
        let secrets = Arc::new(MemorySecrets::default());
        let server = EmbedServer::open(self.data.path(), secrets);
        server
            .save_settings(EmbedServerSettings { base_url: BASE.into(), model: "m".into(), dim: Some(4), ..Default::default() })
            .unwrap();
        server.set_token(Some("k3y")).unwrap();
        Arc::new(server)
    }

    fn session(&self, version: &str) -> Arc<VaultSession> {
        VaultSession::open_in(
            NpSource::Env(repo_root().join("tests/fake-np/np.py")),
            info(version),
            self.vault.path(),
            Consent::Undecided,
            Some(self.np_config()),
            self.data.path().to_path_buf(),
        )
    }

    /// Every request the stand-in received, with the environment of the child that received it.
    fn calls(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.calls.path().join("calls.ndjson")).unwrap_or_default();
        text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn calls_to(&self, method: &str) -> Vec<Value> {
        self.calls().into_iter().filter(|c| c["method"] == method).collect()
    }
}

fn replies() -> Value {
    json!({
        "scan": serde_json::from_str::<Value>(SCAN_REPORT).unwrap(),
        "embed": serde_json::from_str::<Value>(EMBED_REPORT).unwrap(),
        "search": serde_json::from_str::<Value>(SEARCH_REPLY).unwrap(),
    })
}

/// Wait for the first event `pick` accepts.
async fn wait_for<T>(
    events: &mut tokio::sync::broadcast::Receiver<IngestEvent>,
    mut pick: impl FnMut(&IngestEvent) -> Option<T>,
) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, events.recv()).await {
            Ok(Ok(event)) => {
                if let Some(found) = pick(&event) {
                    return found;
                }
            }
            Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
            other => panic!("the event never came: {other:?}"),
        }
    }
}

/// Until the folder is allowed, nothing about it reaches the server: no embed is asked for, the search asks np for
/// words only, and no child is told the address — not even one Jott inherited from the shell it was started from.
/// Allowing it then embeds what was held, from a child that was given the address and the token.
#[tokio::test]
async fn a_folder_sends_nothing_to_the_server_until_it_is_allowed() {
    let _turn = SERIAL.lock().await;
    let h = Harness::new(replies());
    std::env::set_var("NP_EMBED_BASE_URL", "http://left-in-the-shell.example.com");
    let session = h.session("0.10.0");
    session.attach_embed_server(h.server()).await;
    let mut events = session.subscribe_events();

    session.ingest_all();
    let (host, place) = wait_for(&mut events, |e| match e {
        IngestEvent::NeedsServerConsent { host, place } => Some((host.clone(), *place)),
        _ => None,
    })
    .await;
    assert_eq!(host.as_deref(), Some("box.lan:8080"));
    assert_eq!(place, Some(jott_core::chat::Place::Network));

    let found = session.search("a", 5, false, "hybrid", false).await.expect("a search still answers");
    assert!(found.notice.as_deref().unwrap_or_default().contains("words only"), "{:?}", found.notice);
    let searches = h.calls_to("search");
    assert_eq!(searches.len(), 1);
    assert_eq!(searches[0]["params"]["mode"], "keyword", "the query is not sent for embedding");
    assert!(h.calls_to("embed").is_empty(), "nothing was embedded before the folder was allowed");
    assert!(
        h.calls().iter().all(|c| c["embed_base"].is_null() && c["embed_key"].is_null()),
        "no child was told about a server: {:?}",
        h.calls()
    );
    std::env::remove_var("NP_EMBED_BASE_URL");

    session.allow_embed_server().await.expect("allowed");
    wait_for(&mut events, |e| matches!(e, IngestEvent::Embedded(_)).then_some(())).await;
    let embeds = h.calls_to("embed");
    assert_eq!(embeds.len(), 1, "the held notes were embedded once");
    assert_eq!(embeds[0]["embed_base"], BASE);
    assert_eq!(embeds[0]["embed_key"], "k3y");
    assert!(session.embed_server_view().expect("attached").allowed_here);
    session.close().await;

    // The answer is remembered for the next session on the same folder and host.
    let again = h.session("0.10.0");
    again.attach_embed_server(Arc::new(EmbedServer::open(h.data.path(), Arc::new(MemorySecrets::default())))).await;
    assert!(again.embed_server_view().expect("attached").allowed_here);
    again.close().await;
}

/// *Use this server* names the provider, the model, the width and both prefixes, and never the address or the key:
/// those reach np only through its environment. An np older than 0.10.0 is told so before anything is asked.
#[tokio::test]
async fn using_the_server_tells_np_everything_but_where_it_is() {
    let _turn = SERIAL.lock().await;
    let mut replies = replies();
    replies["embeddings.enable"] = json!({"changed": ["embeddings.provider", "embeddings.model", "embeddings.dim"],
        "model": "m", "provider": "openai-compatible", "fetch": null, "persisted_to": "/fake/config.toml"});
    let h = Harness::new(replies);
    let hash = jott_core::hashes::sha256_file(&h.vault.path().join("a.md")).unwrap();
    let mut stamps = Stamps::with_root(h.data.path().to_path_buf(), h.vault.path());
    stamps.mark_embedded("a.md", &hash);
    stamps.save().unwrap();

    let old = h.session("0.9.0");
    old.attach_embed_server(h.server()).await;
    let refused = old.use_embed_server(true).await.expect_err("0.9.0 has no such provider");
    assert_eq!(refused.kind, ErrorKind::NpTooOld);
    assert!(refused.message.contains("0.10.0"), "{}", refused.message);
    assert!(!old.embed_server_view().unwrap().np_supports);
    old.close().await;

    let session = h.session("0.10.0");
    session.attach_embed_server(h.server()).await;
    let mut events = session.subscribe_events();
    session.use_embed_server(true).await.expect("np took it");
    let enables = h.calls_to("embeddings.enable");
    assert_eq!(enables.len(), 1);
    assert_eq!(
        enables[0]["params"],
        json!({"provider": "openai-compatible", "model": "m", "dim": 4, "prefix_doc": "", "prefix_query": ""})
    );
    let sent = enables[0]["params"].to_string();
    assert!(!sent.contains("box.lan") && !sent.contains("k3y"), "{sent}");
    // a.md was embedded by the local model before the switch. Under the server it is owed again, and this folder has
    // not been allowed yet, so the work waits and the question is asked.
    wait_for(&mut events, |e| matches!(e, IngestEvent::NeedsServerConsent { .. }).then_some(())).await;
    session.close().await;
}

/// A folder opened before the shell attached Jott's server settings is already held: np's config names a server,
/// and nothing has said this folder may use it.
#[tokio::test]
async fn a_server_in_nps_config_holds_the_folder_until_jott_knows_about_it() {
    let _turn = SERIAL.lock().await;
    let h = Harness::new(replies());
    let session = h.session("0.10.0");
    let mut events = session.subscribe_events();
    session.ingest_all();
    let host = wait_for(&mut events, |e| match e {
        IngestEvent::NeedsServerConsent { host, .. } => Some(host.clone()),
        _ => None,
    })
    .await;
    assert_eq!(host, None, "no server is set up in Jott, so there is no host to name");
    assert!(h.calls_to("embed").is_empty());
    session.close().await;
}
