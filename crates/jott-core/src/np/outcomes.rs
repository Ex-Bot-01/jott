//! np's result documents as types — and the rule they exist to keep: **a state stays a state**.
//!
//! `locked`, `offline` and a configuration refusal arrive as *data in a result* (spec §5, and
//! F44 in np: a JSON-RPC fault would fire an app's "the backend refused" handler on something
//! it is meant to retry). So they get variants of their own here, and the only things that come
//! back as [`NpFault`] are np's own faults.
//!
//! Every struct mirrors one np document, key for key, with two rules: a field np sends as
//! `null` stays `None` rather than becoming a plausible zero (a semantic-only hit and a hit with
//! bm25 0.0 are different facts — spec §10 renders them differently), and keys this build has no
//! use for are ignored rather than guessed at. What is left out by design is named where it sits.

use super::NpFault;
use serde::de::Deserializer;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// How a search was answered: what we ask for, and what np says it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Hybrid,
    Semantic,
    Keyword,
}

impl Mode {
    /// Every label this build can ask for, in the order a refusal should name them. The list and `label` are two
    /// halves of one contract, so they sit beside each other and a test reads both.
    pub const LABELS: [&'static str; 3] = ["keyword", "hybrid", "semantic"];

    /// Read a label back. `None` is a caller's mistake — the front end chose something this build has never heard
    /// of — and the caller decides the sentence; guessing `hybrid` here would answer a question nobody asked.
    pub fn from_label(label: &str) -> Option<Mode> {
        match label {
            "hybrid" => Some(Mode::Hybrid),
            "semantic" => Some(Mode::Semantic),
            "keyword" => Some(Mode::Keyword),
            _ => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Mode::Hybrid => "hybrid",
            Mode::Semantic => "semantic",
            Mode::Keyword => "keyword",
        }
    }
}

/// The code Jott uses for an answer it could not read. See [`shape_fault`].
pub const SHAPE_FAULT_CODE: i32 = -32099;

/// A result document that is not shaped like the method that sent it.
///
/// This used to borrow `-32603`, np's own internal-error code, on the reasoning that the honest reading was the
/// same. It is not, and the consequence was the one this repo has been burned by before: `IpcError::np_fault` maps
/// `-32603` to `NpGone`, whose whole meaning is "np is not there — go install it", so a future np that renamed one
/// counter in its scan answer would have every search answered "could not reach np" while np sat there answering
/// requests, and indexing would stop for the session behind a sentence telling someone to fix something that was
/// already fixed. `-32099` sits inside JSON-RPC's server-error range and is not a code note-processor sends (see
/// `tests/np_methods.rs` for the fixture's real answers), so it cannot be mistaken for words from the other side.
fn shape_fault(method: &str, what: impl std::fmt::Display) -> NpFault {
    NpFault {
        code: SHAPE_FAULT_CODE,
        message: format!("np's {method} result is not shaped like one: {what}"),
    }
}

/// True when the fault means *np answered, and the answer was missing something Jott needs to read it*.
///
/// Worth a predicate rather than a code comparison at each call site because two places need to know, and they need
/// to know different things: the IPC boundary turns it into a kind that does not tell the person to install np, and
/// the ingest queue keeps the walk owed — a scan that could not be read is not a scan that happened, so dropping the
/// flag would leave a deleted note in np's index until some unrelated save started a cycle.
pub fn is_shape_fault(fault: &NpFault) -> bool {
    fault.code == SHAPE_FAULT_CODE
}

/// `locked` as np writes it: its own three-key document (`command`, `locked`, `waited_ms`) and
/// no counts at all. `Some(true)` means the request never started.
fn is_locked(value: &Value) -> bool {
    value.get("locked").and_then(Value::as_bool).unwrap_or(false)
}

/// The wait np measured, or a fault: "locked" without a duration is np contradicting its own
/// document, and 0 ms would read as "nobody was holding it".
fn waited_ms(value: &Value, method: &str) -> Result<u64, NpFault> {
    value
        .get("waited_ms")
        .and_then(Value::as_u64)
        .ok_or_else(|| shape_fault(method, "said `locked` without saying how long it waited"))
}

// ---------------------------------------------------------------- scan

/// What one scan did. Field-for-field np's `--json` report; the counts are np's, and our own
/// per-file stamps (Task 7) are display-only because np reports aggregates (§18.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanReport {
    pub added: u64,
    pub modified: u64,
    pub moved: u64,
    pub removed: u64,
    pub unchanged: u64,
    /// Paths np could not index. **Paths only, no reason** (§18.5): the tree marks those files
    /// refused and stays silent about why rather than inventing one.
    pub skipped: Vec<String>,
    pub notes: i64,
    pub unresolved_links: i64,
    pub unresolved_targets: Vec<String>,
    /// `INDEX.md` and its shards — the files np wrote, which the tree greys out (spec §9).
    pub index_files: Vec<String>,
    pub elapsed_ms: u64,
    /// Present-and-null is np's distinction between "looked, lost nothing" and "said nothing".
    pub upgrade_orphans: Option<String>,
    pub merged_notes: Option<String>,
    pub recorded_upgrade_orphans: Option<String>,
    pub recorded_merged_notes: Option<String>,
    pub unindexable: Option<Unindexable>,
}

/// The loss record beside a scan: what the walk could not read, and up to eight names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unindexable {
    pub unreadable: u64,
    pub unkeyable: u64,
    pub duplicates: u64,
    pub ambiguous: u64,
    pub names: Vec<String>,
}

// A scan report is a few hundred bytes and one exists per ingest cycle, so it travels by value
// rather than making every reader follow a box.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum ScanOutcome {
    Applied(ScanReport),
    /// Another writer holds the workspace. Brief and rare (§18.9) — retry with backoff, and say
    /// `index behind · retrying`, never "failed" (spec §11).
    Locked { waited_ms: u64 },
}

impl ScanOutcome {
    /// The word the log writes for this outcome (`applied`, `locked`). Same words as the status line's
    /// states, so a line in `jott.jsonl` and a sentence in the window cannot disagree (§11).
    pub fn label(&self) -> &'static str {
        match self {
            ScanOutcome::Applied(_) => "applied",
            ScanOutcome::Locked { .. } => "locked",
        }
    }
}

pub fn scan_outcome(value: &Value) -> Result<ScanOutcome, NpFault> {
    if is_locked(value) {
        return Ok(ScanOutcome::Locked { waited_ms: waited_ms(value, "scan")? });
    }
    serde_json::from_value::<ScanReport>(value.clone())
        .map(ScanOutcome::Applied)
        .map_err(|e| shape_fault("scan", e))
}

// ---------------------------------------------------------------- embed

/// One image link np looked at and would not embed, as `(locator, class)`. The locator is the
/// figure's path, or the linking note's when there was no figure to name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageRefusal {
    pub path: String,
    pub class: String,
}

fn image_refusals<'de, D>(d: D) -> Result<Vec<ImageRefusal>, D::Error>
where
    D: Deserializer<'de>,
{
    let pairs = Vec::<(String, String)>::deserialize(d)?;
    Ok(pairs
        .into_iter()
        .map(|(path, class)| ImageRefusal { path, class })
        .collect())
}

/// What one embed run did. `artifact_check` and `workers` are np's too and stay out on purpose: nothing reads
/// them, and a field nobody uses is a field nobody checks. `fetched` was added when the window gained a "model ready"
/// banner — a download notice has to quote the bytes np fetched, not a size Jott guessed from its own pin.
/// Serialize is for the window's payload; the two directions are not mirrors. np sends
/// `image_refusals` as pairs and this writes objects, because a webview wants named fields while §18.5
/// keeps np's spelling on np's wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbedReport {
    /// The model this run answered questions about — `None` when configuration named none.
    pub model: Option<String>,
    pub chunks_seen: u64,
    pub current: u64,
    pub embedded: u64,
    pub refused_budget: u64,
    pub busy_gap: u64,
    pub errors: u64,
    pub images_seen: u64,
    pub images_embedded: u64,
    pub images_refused: u64,
    pub images_pruned: u64,
    pub images_unchecked: u64,
    pub images_sweep_ran: bool,
    #[serde(deserialize_with = "image_refusals")]
    pub image_refusals: Vec<ImageRefusal>,
    /// np's own caveat string, kept as it wrote it — never promoted to "verified" here.
    pub verification: String,
    pub offline: bool,
    /// The model this run downloaded, when it downloaded one. `None` is the ordinary case — including an embed that
    /// embedded plenty — and must never render as "0 bytes".
    #[serde(default, deserialize_with = "fetched_record")]
    pub fetched: Option<FetchedRecord>,
}

/// np's own record of a fetch: which model arrived, and how big it was in total.
///
/// np also reports `digest-verified` per member and an `origin`; both stay unparsed. Nothing on screen can use them —
/// the banner says which model and how many bytes — and a field nobody reads is a field nobody checks (the same rule
/// that keeps `artifact_check` and `workers` out of `EmbedReport`).
///
/// `bytes_total` is the sum of the members' sizes **only when every member names one**. A model whose second file has
/// no announced size has an unknown total, and a banner that promises "412 MiB" for an 865 MB download is worse than
/// one that says nothing about size at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchedRecord {
    pub id: String,
    pub bytes_total: Option<u64>,
}

#[derive(Deserialize)]
struct RawFetched {
    id: String,
    #[serde(default)]
    members: Vec<RawMember>,
}

#[derive(Deserialize)]
struct RawMember {
    #[serde(default)]
    bytes: Option<u64>,
}

fn fetched_record<'de, D>(d: D) -> Result<Option<FetchedRecord>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<RawFetched>::deserialize(d)?;
    Ok(raw.map(|fetched| {
        let bytes_total = fetched
            .members
            .iter()
            .map(|member| member.bytes)
            .try_fold(0u64, |sum, bytes| Some(sum + bytes?));
        FetchedRecord {
            id: fetched.id,
            // An empty member list is "np told us nothing about size", not "zero bytes".
            bytes_total: if fetched.members.is_empty() { None } else { bytes_total },
        }
    }))
}

/// Why an embed run stopped where it did. Six arms because np has six, and the seventh is for
/// the arm a later np adds: an unrecognised label must never fall through to [`EmbedOutcome::Applied`],
/// which would tell the tree those notes have vectors when the run said it stopped short.
#[allow(clippy::large_enum_variant)] // same reason as `ScanOutcome`
#[derive(Debug, Clone, PartialEq)]
pub enum EmbedOutcome {
    /// Nothing owed after this run — np's `current`.
    Applied(EmbedReport),
    Locked { waited_ms: u64 },
    /// A fetch was allowed and needed and nothing was reached. Names the model still owed; np's
    /// offline arm carries the id and no sentence, so none is written for it (spec §18.5).
    Offline { model_id: Option<String> },
    /// Configuration made embedding impossible before anything was read: `[embeddings]` switched
    /// off, or `model` naming no row. Keyword search keeps working (spec §11).
    Disabled {
        key: Option<String>,
        model_id: Option<String>,
        /// np's own command, present only when the configuration is right and the artifact has
        /// simply never been installed here. Absent means there is no command to offer.
        hint: Option<String>,
    },
    /// A state that stopped the work and names itself with np's label — `artifact-absent`,
    /// `runtime-not-built`, `owed and not produced`, or one from a future build. `detail` is
    /// np's own text where it sent any.
    Refused {
        state: String,
        detail: Option<String>,
        model_id: Option<String>,
    },
}

fn field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

impl EmbedOutcome {
    /// The log's word for this outcome. `refused` covers every state that names itself (`artifact-absent`
    /// and friends): the *which* is in the event and, on a fault, in np's sentence — the log's job is the
    /// shape of the exchange, not a copy of np's documents.
    pub fn label(&self) -> &'static str {
        match self {
            EmbedOutcome::Applied(_) => "applied",
            EmbedOutcome::Locked { .. } => "locked",
            EmbedOutcome::Offline { .. } => "offline",
            EmbedOutcome::Disabled { .. } => "disabled",
            EmbedOutcome::Refused { .. } => "refused",
        }
    }
}

pub fn embed_outcome(value: &Value) -> Result<EmbedOutcome, NpFault> {
    if is_locked(value) {
        return Ok(EmbedOutcome::Locked { waited_ms: waited_ms(value, "embed")? });
    }
    let report = || -> Result<EmbedReport, NpFault> {
        serde_json::from_value::<EmbedReport>(value.clone()).map_err(|e| shape_fault("embed", e))
    };
    let model = field(value, "model");
    match value.get("outcome") {
        // np's `current` is a bare string; every other arm is an object with one key.
        Some(Value::String(label)) if label.as_str() == "current" => Ok(EmbedOutcome::Applied(report()?)),
        Some(Value::String(other)) => Ok(EmbedOutcome::Refused {
            state: other.to_string(),
            detail: None,
            model_id: model,
        }),
        Some(Value::Object(one)) if one.len() == 1 => {
            let (label, detail) = one.iter().next().expect("one key");
            match label.as_str() {
                "configuration-disabled" => Ok(EmbedOutcome::Disabled {
                    key: field(detail, "key"),
                    model_id: field(detail, "id"),
                    hint: field(detail, "hint"),
                }),
                "offline" => Ok(EmbedOutcome::Offline { model_id: field(detail, "id") }),
                // `artifact-absent` sends `model` + `hint`, `not-produced` sends `reason`,
                // `runtime-not-built` sends only `id`; anything else gets what it sent.
                other => Ok(EmbedOutcome::Refused {
                    state: other.to_string(),
                    detail: field(detail, "hint").or_else(|| field(detail, "reason")),
                    model_id: field(detail, "model").or_else(|| field(detail, "id")),
                }),
            }
        }
        _ => Err(shape_fault(
            "embed",
            "no `outcome` to say how the run ended",
        )),
    }
}

// ---------------------------------------------------------------- search

/// One hit. Deliberately no title and no line number: np sends neither (§5), which is why
/// scroll-to-match is ours to compute and "by meaning" is what a vector-only hit can be labelled.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Hit {
    pub path: String,
    pub snippet: Option<String>,
    pub kind: String,
    pub score: f64,
    /// `None` means the keyword half did not answer this hit — not that it scored zero.
    pub bm25: Option<f64>,
    pub cosine: Option<f64>,
    /// 0.5.x (note-processor#6): did this row match a word the person typed? `Some(false)` means np reached it by a
    /// **word beginning**, which the window says rather than letting the row look like an exact match. `None` means np
    /// never word-tested it — a vector-only hit — and is not the same answer as `true`.
    #[serde(default)]
    pub matched_exactly: Option<bool>,
    /// 0.7.0 (F51): the cross-encoder's raw score for this hit. `None` when the rerank stage did not run, or did not
    /// score this hit (beyond the top N, or a figure) — `score` stays retrieval's number either way.
    #[serde(default)]
    pub rerank_score: Option<f64>,
    /// 1-based position in retrieval's order and after the reorder. Both `None` exactly when `rerank_score` is.
    #[serde(default)]
    pub rerank_rank_before: Option<u32>,
    #[serde(default)]
    pub rerank_rank_after: Option<u32>,
    /// For an image hit (`kind == "image"`), the primary live note linking it and the full set of live linking notes.
    #[serde(default)]
    pub source_note: Option<String>,
    #[serde(default)]
    pub linked_notes: Vec<String>,
    #[serde(default)]
    pub linked_from: u32,
}

/// np 0.7.0's `rerank` object on a search answer: whether the stage ran, and np's token for why not. Absent from an
/// older np, which has no stage — `None` on [`SearchAnswer::rerank`], never a made-up "disabled".
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RerankReport {
    pub ran: bool,
    /// `disabled`, `no-candidates`, or a decline cause (`rerank-artifact-missing`, …). `None` when it ran.
    #[serde(default)]
    pub reason: Option<String>,
    /// np's own sentence about a decline, verbatim.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub candidates: u32,
    #[serde(default)]
    pub model: Option<String>,
}

/// A search answer plus its provenance: the four keys that let an empty or half list explain
/// itself (spec §10). np's `note` prose and `fetched` record are not modelled — the status line
/// branches on `mode`, `vectors`, `offline` and `reason`, which are tokens, not sentences.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchAnswer {
    pub hits: Vec<Hit>,
    pub mode: Mode,
    pub vectors: bool,
    pub offline: bool,
    /// np's token for why a half was missing (`provider-disabled`, `no-vectors`, …).
    pub reason: Option<String>,
    /// 0.4.0 (note-processor#5): has this folder ever been scanned? `None` on 0.3.1, which cannot say — and an
    /// unknown answer must not become `false`, because "not indexed" is a diagnosis someone will act on.
    pub indexed: Option<bool>,
    /// Did the keyword half actually run? np's `mode` word alone was the bug: 0.3.1 answered `hybrid` for searches
    /// where only keywords ran, and Jott printed it.
    pub keyword_used: Option<bool>,
    /// …and the vector half. Together with `keyword_used` these are what the window may claim about a result.
    pub semantic_used: Option<bool>,
    /// np's own sentence about what happened to this answer — e.g. "this workspace has never been scanned", or that
    /// it fetched a model while searching. Kept verbatim (§4); shown as Jott's words around it, never rewritten.
    pub note: Option<String>,
    /// 0.5.x (note-processor#6): did np widen any term to word beginnings? `None` on an older np that has no flag —
    /// "did not widen" and "did not say" are different things to print.
    pub prefix_used: Option<bool>,
    /// Which words np widened, as it named them. Empty whenever `prefix_used` is not true, and also when np widened
    /// without telling us which; the window only ever claims the words in this list.
    pub prefix_terms: Vec<String>,
    /// 0.7.0: what the rerank stage did with this answer. `None` from an np that has no stage.
    pub rerank: Option<RerankReport>,
}

#[derive(Deserialize)]
struct RawSearchAnswer {
    hits: Vec<Hit>,
    mode: Mode,
    vectors: bool,
    offline: bool,
    reason: Option<String>,
    #[serde(default)]
    indexed: Option<bool>,
    #[serde(default)]
    keyword_used: Option<bool>,
    #[serde(default)]
    semantic_used: Option<bool>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    prefix_used: Option<bool>,
    #[serde(default)]
    prefix_terms: Vec<String>,
    #[serde(default)]
    rerank: Option<RerankReport>,
}

pub fn search_answer(value: &Value) -> Result<SearchAnswer, NpFault> {
    if value.is_null() {
        // note-processor#11, measured on 0.5.1: `mode:"semantic"` in a folder with no vectors answers
        // `"result": null` — no hits, no `indexed`, no `reason`, nothing on stderr. The shape fault below would call
        // that "not shaped like a search result", which blames np for a thing it does deliberately and tells the
        // person nothing they can act on. It answered; it answered with nothing, and there is a known reason.
        //
        // `-32000` rather than `-32603` on purpose: our own transport failures flatten to `-32603`, which the surface
        // reads as "could not talk to np" — a contradiction about a program that just replied.
        return Err(NpFault {
            code: -32000,
            // `concat!` rather than one padded literal: this sentence is quoted verbatim into the window, and a
            // continuation that keeps its indentation prints as a long line with holes in it.
            message: concat!(
                "note-processor answered this search with nothing at all — no notes and no reason. ",
                "It does that when asked for meanings only in a folder with no vectors yet ",
                "(note-processor#11): index the folder with embeddings, or search by words as well."
            )
            .to_string(),
        });
    }
    serde_json::from_value::<RawSearchAnswer>(value.clone())
        .map(|r| SearchAnswer {
            hits: r.hits,
            mode: r.mode,
            vectors: r.vectors,
            offline: r.offline,
            reason: r.reason,
            indexed: r.indexed,
            keyword_used: r.keyword_used,
            semantic_used: r.semantic_used,
            note: r.note,
            prefix_used: r.prefix_used,
            prefix_terms: r.prefix_terms,
            rerank: r.rerank,
        })
        .map_err(|e| shape_fault("search", e))
}

// ---------------------------------------------------------------- models.list

/// Where one model's artifact stands on this disk, in np's four words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelState {
    Present,
    Missing,
    NoArtifactExpected,
    Mismatch,
    /// A label from a build newer than this code — kept as np wrote it, never guessed at.
    Other(String),
}

impl From<&str> for ModelState {
    fn from(label: &str) -> Self {
        match label {
            "present" => ModelState::Present,
            "missing" => ModelState::Missing,
            "no artifact expected" => ModelState::NoArtifactExpected,
            "mismatch" => ModelState::Mismatch,
            other => ModelState::Other(other.to_string()),
        }
    }
}

fn model_state<'de, D>(d: D) -> Result<ModelState, D::Error>
where
    D: Deserializer<'de>,
{
    let label = String::deserialize(d)?;
    Ok(ModelState::from(label.as_str()))
}

/// One row of `np models list`. The row's prefixes and member files are np's too and are not
/// modelled: nothing in M1 embeds or installs anything, so it has no use for them.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ModelRow {
    pub id: String,
    pub dim: i64,
    /// `None` for a provider with no local weights — np's fact, not a missing value.
    pub sha256: Option<String>,
    pub installed_at: i64,
    #[serde(deserialize_with = "model_state")]
    pub state: ModelState,
}

/// What `models.list` answered — rows, and the reason there are none when the directory itself
/// could not be read.
///
/// np keeps a directory it cannot list a **result** with `models_dir_error` filled rather than a
/// fault. Answering that as "no models" would send the consent gate to ask for a 295 MiB download
/// of an artifact the user already has, so the distinction has to survive this far (§18.6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelListing {
    pub rows: Vec<ModelRow>,
    pub models_dir_error: Option<String>,
    /// What this np build would fetch, and what it costs (note-processor#3): `pinned` is priced from the sha256
    /// table compiled into the binary, so a GUI can name a download's size before any transport is asked. Empty on
    /// 0.3.1, which quoted nothing — that is *unknown*, and the prompt says "a model" instead of a number.
    pub pinned: Vec<PinnedModel>,
    /// What np is downloading **right now**, read from its fetch markers. A marker is a file on disk, so this
    /// answers even when no progress line reached the window — which is what makes a 295 MB fetch something a
    /// person can see rather than something they hope for.
    ///
    /// A marker outlives a killed process: np leaves it where it was. So `Some` here means "bytes were counted",
    /// not "bytes are moving"; the window shows this only while the count advances (`modelStatus.ts`,
    /// `bytesAdvanced`), and asks again rather than trusting one reading.
    pub fetching: Vec<FetchProgress>,
    /// 0.7.0: the reranker this np pins and what its models directory holds for it. `None` from an older np, and
    /// from a 0.7.0 build that pins none (np sends `null` there).
    pub reranker: Option<RerankerListing>,
}

/// np's `reranker` entry in `models.list`. It is deliberately not a [`ModelRow`]: a reranker has no `models` row in
/// np, so it can never be picked as an embedder.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RerankerListing {
    pub id: String,
    /// np's verdict on the file, in its own words: `absent`, `present, size matches the pin`,
    /// `present, size differs from the pin`.
    pub state: String,
    #[serde(default)]
    pub pinned_bytes: Option<u64>,
}

impl RerankerListing {
    /// The one state in which a reranked search can run. Size only, which is what np's listing can say without
    /// reading 636 MB; np checks the digest itself before it loads the bytes.
    pub fn present(&self) -> bool {
        self.state == "present, size matches the pin"
    }
}

/// One of np's fetch markers: a model id and how far its bytes have come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchProgress {
    pub id: String,
    pub bytes_done: u64,
    /// The size the transfer announced, when it announced one (np's §12 rule 12). `None` is unknown, not zero.
    pub bytes_total: Option<u64>,
}

/// One entry of np's `pinned` table: an id, the members it needs, and their total bytes when np knew them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedModel {
    pub id: String,
    pub bytes_total: Option<u64>,
}

impl ModelListing {
    /// Whether the model's bytes are here — the one question the consent gate asks before it
    /// offers a download. An unreadable models directory answers "no", and its caller reads
    /// `models_dir_error` before saying anything about a download.
    pub fn artifact_present(&self, id: &str) -> bool {
        self.rows
            .iter()
            .any(|row| row.id == id && row.state == ModelState::Present)
    }

    /// Bytes a download of `id` would take, from np's own table. `None` means no price is known — never 0.
    pub fn price_of(&self, id: &str) -> Option<u64> {
        self.pinned.iter().find(|p| p.id == id).and_then(|p| p.bytes_total)
    }

    /// The price of what a fresh np would fetch on its own: the built-in default, quoted as the table's one entry.
    /// Deliberately refuses to guess when np quoted several and none was named — picking one at random is how a
    /// consent prompt ends up promising 310 MB for an 865 MB download.
    /// The download to speak about, when np reports one. A vision model arrives as `main` plus an `mmproj`, so
    /// several markers can exist at once; the window names one and says how many there are rather than adding two
    /// byte counts that measure different files. Lowest id first, because a person re-reading the banner seconds
    /// later must not see it switch models for no reason.
    pub fn download(&self) -> Option<FetchProgress> {
        let reranker = self.reranker.as_ref().map(|r| r.id.as_str());
        // The reranker's fetch has its own line in the window (`reranker_download`); counting it here would put
        // 636 MB of ranking model under a banner about the embedding model.
        self.fetching
            .iter()
            .filter(|f| Some(f.id.as_str()) != reranker)
            .min_by(|a, b| a.id.cmp(&b.id))
            .cloned()
    }

    /// np's marker for a reranker download in flight, when there is one.
    pub fn reranker_download(&self) -> Option<FetchProgress> {
        let id = self.reranker.as_ref()?.id.as_str();
        self.fetching.iter().find(|f| f.id == id).cloned()
    }

    pub fn only_price(&self) -> Option<u64> {
        match self.pinned.as_slice() {
            [one] => one.bytes_total,
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct RawListing {
    models: Vec<ModelRow>,
    models_dir_error: Option<String>,
    #[serde(default)]
    pinned: Option<Vec<RawPinned>>,
    #[serde(default)]
    fetching: Option<Vec<RawFetching>>,
    #[serde(default)]
    reranker: Option<RerankerListing>,
}

#[derive(Deserialize)]
struct RawFetching {
    id: String,
    #[serde(default)]
    bytes_done: u64,
    #[serde(default)]
    bytes_total: Option<u64>,
}

#[derive(Deserialize)]
struct RawPinned {
    id: String,
    /// np spells it `bytes_total`; a build that quotes a model without knowing its size omits it.
    #[serde(default)]
    bytes_total: Option<u64>,
}

pub fn model_listing(value: &Value) -> Result<ModelListing, NpFault> {
    serde_json::from_value::<RawListing>(value.clone())
        .map(|r| ModelListing {
            rows: r.models,
            models_dir_error: r.models_dir_error,
            pinned: r
                .pinned
                .unwrap_or_default()
                .into_iter()
                .map(|p| PinnedModel { id: p.id, bytes_total: p.bytes_total })
                .collect(),
            fetching: r
                .fetching
                .unwrap_or_default()
                .into_iter()
                .map(|f| FetchProgress { id: f.id, bytes_done: f.bytes_done, bytes_total: f.bytes_total })
                .collect(),
            reranker: r.reranker,
        })
        .map_err(|e| shape_fault("models.list", e))
}

/// What one of np's two consent doors answered (0.5.0+, note-processor#7). Every field is np's own: which keys it
/// moved, what the provider is now, which model it kept in mind, where it wrote that down, and what the fetch will
/// cost if it has to happen.
///
/// `provider` is `None` only when np sent no key at all — a different fact from its `"none"`, which means embeddings
/// are switched off on purpose. Same reasoning for `persisted_to`: absent does not mean "the file we would have
/// guessed", it means np did not say, and the card has to be able to speak without inventing a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnableAnswer {
    /// The keys np changed, in the order it named them. Empty is a real answer: enabling what is already enabled
    /// writes no bytes at all.
    pub changed: Vec<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub persisted_to: Option<PathBuf>,
    /// np's `fetch.bytes_total` — the price of the download, quoted rather than guessed. `None` when np quoted no
    /// fetch, which is not the same as a free one.
    pub fetch_bytes: Option<u64>,
}

impl EnableAnswer {
    /// Did np leave embeddings switched on? `"none"` and an absent key both answer no; only `"local-model"` says yes.
    pub fn provider_set(&self) -> bool {
        self.provider.as_deref() == Some("local-model")
    }
}

#[derive(Deserialize)]
pub struct RawEnableAnswer {
    #[serde(default)]
    changed: Vec<String>,
    provider: Option<String>,
    model: Option<String>,
    #[serde(rename = "persisted_to")]
    persisted_to: Option<PathBuf>,
    fetch: Option<Value>,
}

impl RawEnableAnswer {
    pub fn into_answer(self) -> EnableAnswer {
        EnableAnswer {
            changed: self.changed,
            provider: self.provider,
            model: self.model,
            persisted_to: self.persisted_to,
            fetch_bytes: self
                .fetch
                .as_ref()
                .and_then(|fetch| fetch.get("bytes_total"))
                .and_then(Value::as_u64),
        }
    }
}

// ---------------------------------------------------------------- items.list

/// One task as np 0.9.0 reads it back: a checkbox or status marker, with its anchor, nesting and the date of its note.
///
/// Jott never parses tasks itself — the link index it once kept for want of np's is the example not to repeat — so
/// every fact the daily loop uses comes from here, in np's own spelling.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct NpItem {
    pub path: String,
    #[serde(default)]
    pub title: Option<String>,
    pub line: u64,
    pub text: String,
    /// `open`, `done` or `paused`.
    pub state: String,
    #[serde(default)]
    pub marker: Option<String>,
    /// Without its caret: `t-7f3a`.
    #[serde(default)]
    pub anchor: Option<String>,
    #[serde(default)]
    pub depth: u64,
    /// The line of the item this one is nested under, in the same note.
    #[serde(default)]
    pub parent_line: Option<u64>,
    /// `YYYY-MM-DD`: the note's date, or its file's modification day.
    pub date: String,
    /// `frontmatter`, `filename` or `mtime` — only the first two are dates somebody wrote.
    pub date_source: String,
}

impl NpItem {
    pub fn is_open(&self) -> bool {
        self.state == "open"
    }

    /// Whether the date is one the note names, rather than the day its file was last touched.
    pub fn has_written_date(&self) -> bool {
        self.date_source == "frontmatter" || self.date_source == "filename"
    }
}

/// `items.list`'s answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemsAnswer {
    /// `false` when nobody has scanned the vault: then the empty list says nothing about what is open.
    pub indexed: bool,
    pub total: u64,
    pub truncated: bool,
    pub items: Vec<NpItem>,
}

#[derive(Deserialize)]
struct RawItemsAnswer {
    indexed: bool,
    total: u64,
    truncated: bool,
    items: Vec<NpItem>,
}

pub fn items_answer(value: &Value) -> Result<ItemsAnswer, NpFault> {
    serde_json::from_value::<RawItemsAnswer>(value.clone())
        .map(|raw| ItemsAnswer {
            indexed: raw.indexed,
            total: raw.total,
            truncated: raw.truncated,
            items: raw.items,
        })
        .map_err(|e| shape_fault("items.list", e))
}

// ---------------------------------------------------------------- links.list

/// One resolved prose link edge from `np`'s `links.list` (F48).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LinkEdge {
    pub src: String,
    pub dst: String,
    pub kind: String,
    pub target: String,
    pub line: u32,
}

/// One unresolved or ambiguous prose link from `np`'s `links.list` (F48).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct UnresolvedLink {
    pub src: String,
    pub kind: String,
    pub target: String,
    pub line: u32,
}

/// `links.list`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct LinksAnswer {
    pub indexed: bool,
    #[serde(default)]
    pub edges: Vec<LinkEdge>,
    #[serde(default)]
    pub unresolved: Vec<UnresolvedLink>,
}

pub fn links_answer(value: &Value) -> Result<LinksAnswer, NpFault> {
    serde_json::from_value::<LinksAnswer>(value.clone()).map_err(|e| shape_fault("links.list", e))
}
