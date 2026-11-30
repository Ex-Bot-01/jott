//! The daily loop through the session: `open_today` carries the last day's open tasks and tags their originals,
//! `set_task_done` ticks a box and refuses a line that moved, `items` reads np 0.9.0's `items.list`.
//!
//! np is the fake stand-in for every case but the last, which runs a real np when `JOTT_REAL_NP` names one — the
//! only way to prove the window and np agree about what an item is.

mod common;

use common::{fake_np_path, scenario, unreachable_np};
use jott_core::ipc::{ErrorKind, ItemsQuery, VaultSession};
use jott_core::np::resolve::NpSource;
use jott_core::np::{NpFeatures, NpInfo};
use jott_core::vault::store::Consent;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

fn info(version: &str) -> NpInfo {
    NpInfo {
        version: version.into(),
        protocol: 1,
        methods: ["initialize", "scan", "embed", "search", "items.list", "status.get", "shutdown"]
            .into_iter()
            .map(str::to_string)
            .collect(),
        features: NpFeatures { local_model: false, fetch: false, vision: false },
        data_dir: "/fake/data".into(),
        progress: true,
    }
}

struct Harness {
    data: tempfile::TempDir,
    vault: tempfile::TempDir,
}

impl Harness {
    fn new() -> Harness {
        Harness { data: tempfile::tempdir().expect("data dir"), vault: tempfile::tempdir().expect("vault dir") }
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.vault.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).expect("parent");
        std::fs::write(path, text).expect("write");
    }

    fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.vault.path().join(rel)).expect("read")
    }

    fn session(&self, np: NpSource, version: &str) -> Arc<VaultSession> {
        VaultSession::open_in(np, info(version), self.vault.path(), Consent::Declined, None, self.data.path().to_path_buf())
    }
}

fn fake_np() -> NpSource {
    NpSource::Env(fake_np_path())
}

const SCAN_REPORT: &str = r#"{"added": 0, "modified": 0, "moved": 0, "removed": 0, "unchanged": 2,
    "skipped": [], "notes": 2, "unresolved_links": 0, "unresolved_targets": [],
    "index_files": ["INDEX.md"], "elapsed_ms": 7, "upgrade_orphans": null, "merged_notes": null,
    "recorded_upgrade_orphans": null, "recorded_merged_notes": null, "unindexable": null}"#;

fn item(path: &str, line: u64, text: &str, state: &str, anchor: Option<&str>, parent: Option<u64>) -> Value {
    json!({
        "path": path, "title": "t", "line": line, "text": text, "state": state,
        "marker": if state == "done" { "[x]" } else { "[ ]" }, "anchor": anchor,
        "depth": u64::from(parent.is_some()), "parent_line": parent,
        "date": "2026-11-28", "date_source": "frontmatter"
    })
}

const MAIN: &str = "---\ndate: 2026-11-28\n---\n# Friday\n\n- [ ] Send offer ^t-7f3a\n  - [ ] Check prices\n- [x] Book room\n";
const MEETING: &str = "---\ndate: 2026-11-28\n---\n# Meeting\r\n\r\n- [ ] Call Anna\r\n";

fn day_items() -> Value {
    json!({
        "indexed": true, "total": 4, "truncated": false,
        "items": [
            item("daily/2026-11-28.md", 6, "Send offer", "open", Some("t-7f3a"), None),
            item("daily/2026-11-28.md", 7, "Check prices", "open", None, Some(6)),
            item("daily/2026-11-28.md", 8, "Book room", "done", None, None),
            item("daily/2026-11-28-meeting.md", 6, "Call Anna", "open", None, None),
        ]
    })
}

#[tokio::test]
async fn opening_today_carries_the_last_days_open_tasks_and_tags_their_originals() {
    let harness = Harness::new();
    harness.write("daily/2026-11-28.md", MAIN);
    harness.write("daily/2026-11-28-meeting.md", MEETING);
    let _scenario = scenario(json!({
        "replies": { "scan": serde_json::from_str::<Value>(SCAN_REPORT).unwrap(), "items.list": day_items() }
    })).await;
    let session = harness.session(fake_np(), "0.9.0");

    let outcome = session.open_today("2026-11-30").await.expect("today opens");
    assert_eq!(outcome.rel, "daily/2026-11-30.md");
    assert!(outcome.created);
    assert_eq!(outcome.carried_from.as_deref(), Some("2026-11-28"));
    assert_eq!((outcome.carried, outcome.tagged, outcome.untagged), (3, 2, 0));

    let today = harness.read("daily/2026-11-30.md");
    assert!(today.starts_with("---\ndate: 2026-11-30\n---\n# Monday, 30 November 2026\n\n## Today\n<!-- np:todo:start -->\n"));
    let fence: Vec<&str> = today
        .lines()
        .skip_while(|l| *l != "<!-- np:todo:start -->")
        .skip(1)
        .take_while(|l| *l != "<!-- np:todo:end -->")
        .collect();
    assert_eq!(fence.len(), 3, "{today}");
    assert_eq!(fence[0], "- [ ] Send offer ^t-7f3a");
    assert!(fence[1].starts_with("  - [ ] Check prices ^t-"), "{}", fence[1]);
    assert!(fence[2].starts_with("- [ ] Call Anna ^t-"), "{}", fence[2]);

    // The originals carry the same new IDs, and every other byte — the meeting note's CRLF included — is as it was.
    let check_id = fence[1].rsplit('^').next().unwrap();
    let anna_id = fence[2].rsplit('^').next().unwrap();
    assert_eq!(
        harness.read("daily/2026-11-28.md"),
        MAIN.replace("  - [ ] Check prices\n", &format!("  - [ ] Check prices ^{check_id}\n"))
    );
    assert_eq!(
        harness.read("daily/2026-11-28-meeting.md"),
        MEETING.replace("- [ ] Call Anna\r\n", &format!("- [ ] Call Anna ^{anna_id}\r\n"))
    );

    // A second open writes nothing.
    let again = session.open_today("2026-11-30").await.expect("today opens again");
    assert!(!again.created);
    assert_eq!(harness.read("daily/2026-11-30.md"), today);
    session.close().await;
}

#[tokio::test]
async fn a_line_that_moved_keeps_its_bytes_and_its_task_is_still_carried() {
    let harness = Harness::new();
    // np indexed "Call Anna" on line 6; the note now says something else there.
    harness.write("daily/2026-11-28-meeting.md", "---\ndate: 2026-11-28\n---\n# Meeting\n\n- [ ] Call Bo instead\n");
    let _scenario = scenario(json!({
        "replies": {
            "scan": serde_json::from_str::<Value>(SCAN_REPORT).unwrap(),
            "items.list": {"indexed": true, "total": 1, "truncated": false,
                           "items": [item("daily/2026-11-28-meeting.md", 6, "Call Anna", "open", None, None)]}
        }
    })).await;
    let session = harness.session(fake_np(), "0.9.0");
    let outcome = session.open_today("2026-11-30").await.expect("today opens");
    assert_eq!((outcome.carried, outcome.tagged, outcome.untagged), (1, 0, 1));
    assert_eq!(
        harness.read("daily/2026-11-28-meeting.md"),
        "---\ndate: 2026-11-28\n---\n# Meeting\n\n- [ ] Call Bo instead\n"
    );
    assert!(harness.read("daily/2026-11-30.md").contains("- [ ] Call Anna ^t-"));
    session.close().await;
}

#[tokio::test]
async fn the_first_day_gets_an_empty_fence_and_a_bad_day_is_refused() {
    let harness = Harness::new();
    let _scenario = scenario(json!({
        "replies": {
            "scan": serde_json::from_str::<Value>(SCAN_REPORT).unwrap(),
            "items.list": {"indexed": true, "total": 0, "truncated": false, "items": []}
        }
    })).await;
    let session = harness.session(fake_np(), "0.9.0");
    assert!(session.open_today("2026-02-30").await.is_err());
    let outcome = session.open_today("2026-11-30").await.expect("today opens");
    assert_eq!((outcome.carried_from, outcome.carried), (None, 0));
    assert!(harness.read("daily/2026-11-30.md").contains("<!-- np:todo:start -->\n<!-- np:todo:end -->"));
    session.close().await;
}

#[tokio::test]
async fn an_np_without_items_list_is_too_old_not_gone() {
    let harness = Harness::new();
    let _scenario = scenario(json!({ "replies": {} })).await;
    let session = harness.session(fake_np(), "0.8.1");
    let err = session.items(ItemsQuery::default()).await.expect_err("0.8.1 has no items.list");
    assert_eq!(err.kind, ErrorKind::NpTooOld, "{}", err.message);
    session.close().await;
}

#[tokio::test]
async fn ticking_writes_the_box_and_refuses_a_line_that_moved() {
    let harness = Harness::new();
    harness.write("daily/2026-11-30.md", "## Today\r\n- [ ] Send offer ^t-7f3a\r\n");
    let session = harness.session(unreachable_np(), "0.9.0");
    session.set_task_done("daily/2026-11-30.md", 2, "Send offer", true).expect("ticked");
    assert_eq!(harness.read("daily/2026-11-30.md"), "## Today\r\n- [x] Send offer ^t-7f3a\r\n");
    session.set_task_done("daily/2026-11-30.md", 2, "Send offer", false).expect("unticked");
    assert_eq!(harness.read("daily/2026-11-30.md"), "## Today\r\n- [ ] Send offer ^t-7f3a\r\n");
    let err = session.set_task_done("daily/2026-11-30.md", 1, "Send offer", true).expect_err("line 1 is a heading");
    assert_eq!(err.kind, ErrorKind::ChangedOnDisk);
    assert_eq!(harness.read("daily/2026-11-30.md"), "## Today\r\n- [ ] Send offer ^t-7f3a\r\n");
}

#[tokio::test]
async fn a_further_note_for_the_day_gets_the_date_and_a_free_name() {
    let harness = Harness::new();
    let session = harness.session(unreachable_np(), "0.9.0");
    let rel = session.new_day_note("2026-11-30", Some("Customer call")).expect("created");
    assert_eq!(rel, "daily/2026-11-30-customer-call.md");
    assert_eq!(harness.read(&rel), "---\ndate: 2026-11-30\n---\n# Customer call — Monday, 30 November 2026\n\n");
    assert_eq!(session.new_day_note("2026-11-30", None).expect("created"), "daily/2026-11-30-2.md");
    session.close().await;
}

/// **The real np agrees.** Runs only where `JOTT_REAL_NP` names an np 0.9.0 binary: scan a vault with a day of notes,
/// open the next day, and ask np what it now stores — the carried tasks under the same anchors in both files.
#[tokio::test]
async fn with_a_real_np_the_carried_tasks_and_their_originals_share_anchors() {
    let Ok(np) = std::env::var("JOTT_REAL_NP") else {
        eprintln!("NOT COVERAGE: JOTT_REAL_NP is unset, so no real np was asked");
        return;
    };
    let harness = Harness::new();
    harness.write("daily/2026-11-28.md", MAIN);
    harness.write("daily/2026-11-28-meeting.md", MEETING);
    // np keeps its index under its data dir; point it at this test's own.
    std::env::set_var("XDG_DATA_HOME", harness.data.path().join("np-data"));
    std::env::set_var("LOCALAPPDATA", harness.data.path().join("np-data"));
    std::env::set_var("NP_NO_AUTO_FETCH", "1");
    let session = harness.session(NpSource::Env(PathBuf::from(np)), "0.9.0");

    let outcome = session.open_today("2026-11-30").await.expect("today opens");
    assert_eq!((outcome.carried, outcome.tagged, outcome.untagged), (3, 2, 0), "{outcome:?}");
    session.pool().scan(harness.vault.path()).await.expect("rescan");
    let open = session
        .items(ItemsQuery { state: vec!["open".into()], prefix: Some("daily/".into()), ..ItemsQuery::default() })
        .await
        .expect("items");
    let today: Vec<_> = open.items.iter().filter(|i| i.path == "daily/2026-11-30.md").collect();
    assert_eq!(today.len(), 3, "{open:?}");
    assert_eq!(today[1].depth, 1);
    assert_eq!(today[1].parent_line, Some(today[0].line));
    for task in &today {
        let anchor = task.anchor.as_deref().expect("every carried task has an anchor");
        let elsewhere = open.items.iter().filter(|i| i.anchor.as_deref() == Some(anchor)).count();
        assert_eq!(elsewhere, 2, "{anchor} should be in today's file and its original: {open:?}");
    }
    session.close().await;
}
