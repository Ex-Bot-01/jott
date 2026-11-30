//! The daily loop's pure half: which tasks a new day inherits, what today's file says, and the two one-line edits
//! (tagging a carried task with its ID, ticking a box).
//!
//! Nothing here touches the disk or np. `VaultSession` reads the items from np, hands them in, and writes what comes
//! back through the same `write_note` every save uses — so the watcher, the ingest queue and the history see these
//! writes exactly as they see a person's.
//!
//! The shape of the file and the rules are the daily-loop spec's (`docs/superpowers/specs/2026-11-30-daily-loop-design.md`):
//! - today's file is `daily/YYYY-MM-DD.md`, with the date in its frontmatter and its heading;
//! - its `## Today` section holds the tasks between `<!-- np:todo:start -->` and `<!-- np:todo:end -->`;
//! - a new day inherits every **open** task from every daily note of the **last day that has one** — the last day
//!   written, not "yesterday", so a weekend or a holiday loses nothing;
//! - a carried task keeps its anchor; one without an anchor gets a fresh one, written onto its original line too, so
//!   the original and the copy are one task.

use crate::np::NpItem;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};

/// The folder daily notes live in. np's own design picked it (decision memo §4), and the folder is what the start
/// page and the carry-over both filter on.
pub const DAILY_DIR: &str = "daily/";

/// The fence lines. The name is np's (ADR 0005), kept so a vault reads the same whichever program wrote the fence.
pub const FENCE_START: &str = "<!-- np:todo:start -->";
pub const FENCE_END: &str = "<!-- np:todo:end -->";

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// `(year, month, day)` for a `YYYY-MM-DD` the calendar has, or nothing. The window's clock sends the day, and a day
/// that does not exist must be refused before it becomes a file name.
pub fn parse_day(text: &str) -> Option<(i64, u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let number = |range: std::ops::Range<usize>| -> Option<u32> {
        let part = &text[range];
        if part.bytes().all(|b| b.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (1..=days).contains(&day).then_some((i64::from(year), month, day))
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm), for the weekday.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// `Monday, 30 November 2026` — the heading a person reads at the top of the day.
pub fn day_heading(day: &str) -> Option<String> {
    let (year, month, dom) = parse_day(day)?;
    // 1970-01-01 was a Thursday, index 3 from Monday.
    let weekday = (days_from_civil(year, month, dom) + 3).rem_euclid(7) as usize;
    Some(format!("{}, {dom} {} {year}", WEEKDAYS[weekday], MONTHS[month as usize - 1]))
}

/// The path of a day's main file.
pub fn today_rel(day: &str) -> String {
    format!("{DAILY_DIR}{day}.md")
}

/// Whether `path` is one of `day`'s daily notes: the main file, or `daily/<day>-…`, `daily/<day>_…`, `daily/<day> …`.
fn is_note_of_day(path: &str, day: &str) -> bool {
    let Some(rest) = path.strip_prefix(DAILY_DIR).and_then(|rest| rest.strip_prefix(day)) else {
        return false;
    };
    // Only directly in `daily/`, never a subfolder that happens to start with the date.
    !rest.contains('/') && (rest == ".md" || rest.starts_with(['-', '_', ' ']) && rest.ends_with(".md"))
}

/// The newest day before `today` that has a daily note np knows a written date for.
pub fn last_day(items: &[NpItem], today: &str) -> Option<String> {
    items
        .iter()
        .filter(|item| item.path.starts_with(DAILY_DIR) && item.has_written_date() && item.date.as_str() < today)
        .map(|item| item.date.clone())
        .max()
}

/// One task a new day inherits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    pub text: String,
    /// The anchor it already has; `None` until one is minted.
    pub anchor: Option<String>,
    /// Nesting among the carried tasks only: a child whose parent stayed behind moves up to where the parent was.
    pub depth: usize,
    /// Where it was written, so a minted anchor can go back onto that line.
    pub source: String,
    pub line: u64,
}

/// Every open task of `day`'s daily notes, in reading order: the main file first, then the day's other notes by
/// name, each top to bottom. A task carried twice under one anchor is carried once.
pub fn carry(items: &[NpItem], day: &str) -> Vec<Carried> {
    let mut notes: Vec<&str> = items
        .iter()
        .filter(|item| is_note_of_day(&item.path, day))
        .map(|item| item.path.as_str())
        .collect();
    notes.sort_by(|a, b| {
        let main = today_rel(day);
        (*a != main).cmp(&(*b != main)).then_with(|| a.cmp(b))
    });
    notes.dedup();

    let mut seen_anchors: HashSet<String> = HashSet::new();
    let mut carried = Vec::new();
    for note in notes {
        let mut in_note: Vec<&NpItem> = items.iter().filter(|item| item.path == note).collect();
        in_note.sort_by_key(|item| item.line);
        let by_line: HashMap<u64, &NpItem> = in_note.iter().map(|item| (item.line, *item)).collect();
        for item in in_note.iter().filter(|item| item.is_open() && !item.text.trim().is_empty()) {
            if let Some(anchor) = &item.anchor {
                if !seen_anchors.insert(anchor.clone()) {
                    continue;
                }
            }
            // Depth counts only the ancestors that are carried too, which is what promotes the child of a finished
            // task to its parent's place rather than leaving it indented under nothing.
            let mut depth = 0;
            let mut parent = item.parent_line;
            let mut hops = 0;
            while let Some(line) = parent {
                let Some(ancestor) = by_line.get(&line) else { break };
                if ancestor.is_open() && !ancestor.text.trim().is_empty() {
                    depth += 1;
                }
                parent = ancestor.parent_line;
                hops += 1;
                if hops > 64 {
                    break; // a parent chain np could never produce; refuse to loop on it
                }
            }
            carried.push(Carried {
                text: item.text.clone(),
                anchor: item.anchor.clone(),
                depth,
                source: item.path.clone(),
                line: item.line,
            });
        }
    }
    carried
}

/// A fresh anchor, `t-` and six characters from `[0-9a-z]`, that `taken` does not hold.
///
/// The randomness is the standard library's per-process hasher keys plus a counter — enough to make two IDs minted a
/// second apart differ, and the `taken` check is what makes them unique within the vault.
pub fn mint_anchor(taken: &HashSet<String>) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    loop {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or(0),
        );
        let mut value = hasher.finish();
        let mut tail = String::with_capacity(6);
        for _ in 0..6 {
            tail.push(ALPHABET[(value % 36) as usize] as char);
            value /= 36;
        }
        let anchor = format!("t-{tail}");
        if !taken.contains(&anchor) {
            return anchor;
        }
    }
}

/// Today's file, LF throughout: date frontmatter, the day's heading, the fence with the carried tasks, a notes section.
pub fn render_today(day: &str, carried: &[Carried]) -> Option<String> {
    let heading = day_heading(day)?;
    let mut text = format!("---\ndate: {day}\n---\n# {heading}\n\n## Today\n{FENCE_START}\n");
    for task in carried {
        text.push_str(&"  ".repeat(task.depth));
        text.push_str("- [ ] ");
        text.push_str(task.text.trim());
        if let Some(anchor) = &task.anchor {
            text.push_str(" ^");
            text.push_str(anchor);
        }
        text.push('\n');
    }
    text.push_str(FENCE_END);
    text.push_str("\n\n## Notes\n\n");
    Some(text)
}

/// A further note for the same day: date frontmatter and the day's heading, and nothing else.
pub fn render_day_note(day: &str, title: Option<&str>) -> Option<String> {
    let heading = day_heading(day)?;
    let title = title.map(str::trim).filter(|t| !t.is_empty());
    Some(match title {
        Some(title) => format!("---\ndate: {day}\n---\n# {title} — {heading}\n\n"),
        None => format!("---\ndate: {day}\n---\n# {heading}\n\n"),
    })
}

/// The name for a further note of `day`: `daily/<day>-<slug>.md` from a title, else `daily/<day>-<n>.md` with the
/// first `n` from 2 that `taken` does not hold.
pub fn day_note_rel(day: &str, title: Option<&str>, taken: impl Fn(&str) -> bool) -> String {
    let slug: String = title
        .unwrap_or_default()
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or(c) } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if slug.is_empty() { None } else { Some(format!("{DAILY_DIR}{day}-{slug}")) };
    if let Some(base) = &base {
        let rel = format!("{base}.md");
        if !taken(&rel) {
            return rel;
        }
    }
    let stem = base.unwrap_or_else(|| format!("{DAILY_DIR}{day}"));
    (2..)
        .map(|n| format!("{stem}-{n}.md"))
        .find(|rel| !taken(rel))
        .expect("an unbounded range finds a free name")
}

/// The bytes of one 1-based line, without its `\n` and without a trailing `\r`, and where that content ends.
fn line_span(bytes: &[u8], line: u64) -> Option<(usize, usize)> {
    let mut start = 0usize;
    for _ in 1..line {
        start += bytes[start..].iter().position(|&b| b == b'\n')? + 1;
    }
    if start > bytes.len() {
        return None;
    }
    let mut end = bytes[start..].iter().position(|&b| b == b'\n').map_or(bytes.len(), |n| start + n);
    if end > start && bytes[end - 1] == b'\r' {
        end -= 1;
    }
    Some((start, end))
}

/// Whether a line still says what np reported: it holds the task's text. The line is the author's, so this is the
/// guard against writing onto a line that moved since the scan — a mismatch is refused, never guessed around.
fn says(content: &str, expected: &str) -> bool {
    let expected = expected.trim();
    !expected.is_empty() && content.contains(expected)
}

/// `bytes` with ` ^<anchor>` appended to line `line`, when that line still holds `expected` and carries no anchor yet;
/// nothing otherwise. Line endings and every other byte stay as they were.
pub fn tag_line(bytes: &[u8], line: u64, expected: &str, anchor: &str) -> Option<Vec<u8>> {
    let (start, end) = line_span(bytes, line)?;
    let content = std::str::from_utf8(&bytes[start..end]).ok()?;
    if !says(content, expected) || content.contains("^t-") {
        return None;
    }
    let trimmed_end = start + content.trim_end().len();
    let mut out = Vec::with_capacity(bytes.len() + anchor.len() + 2);
    out.extend_from_slice(&bytes[..trimmed_end]);
    out.extend_from_slice(b" ^");
    out.extend_from_slice(anchor.as_bytes());
    out.extend_from_slice(&bytes[trimmed_end..]);
    Some(out)
}

/// Why a tick was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TickRefusal {
    /// The line no longer holds the task np reported, or holds no checkbox.
    Moved,
}

/// `bytes` with line `line`'s checkbox set to done (`[x]`) or open (`[ ]`). `Ok(None)` when it already says that.
pub fn tick(bytes: &[u8], line: u64, expected: &str, done: bool) -> Result<Option<Vec<u8>>, TickRefusal> {
    let (start, end) = line_span(bytes, line).ok_or(TickRefusal::Moved)?;
    let content = std::str::from_utf8(&bytes[start..end]).map_err(|_| TickRefusal::Moved)?;
    if !says(content, expected) {
        return Err(TickRefusal::Moved);
    }
    // The first box standing on its own: at the start of the line or after whitespace, which is np's rule for what a
    // checkbox is.
    let boxed = content.char_indices().find_map(|(at, _)| {
        let rest = &content[at..];
        let spaced = content[..at].chars().next_back().is_none_or(char::is_whitespace);
        let is_box = rest.len() >= 3 && matches!(&rest.as_bytes()[..3], b"[ ]" | b"[x]" | b"[X]");
        (spaced && is_box).then_some(at)
    });
    let at = boxed.ok_or(TickRefusal::Moved)?;
    let now_done = content.as_bytes()[at + 1] != b' ';
    if now_done == done {
        return Ok(None);
    }
    let mut out = bytes.to_vec();
    out[start + at + 1] = if done { b'x' } else { b' ' };
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, line: u64, text: &str, state: &str, anchor: Option<&str>, parent: Option<u64>) -> NpItem {
        NpItem {
            path: path.into(),
            title: None,
            line,
            text: text.into(),
            state: state.into(),
            marker: Some(if state == "done" { "[x]" } else { "[ ]" }.into()),
            anchor: anchor.map(Into::into),
            depth: u64::from(parent.is_some()),
            parent_line: parent,
            date: path.trim_start_matches("daily/").get(..10).unwrap_or("2026-11-01").into(),
            date_source: "filename".into(),
        }
    }

    #[test]
    fn days_and_headings() {
        assert_eq!(day_heading("2026-11-30").as_deref(), Some("Monday, 30 November 2026"));
        assert_eq!(day_heading("2024-02-29").as_deref(), Some("Thursday, 29 February 2024"));
        assert_eq!(day_heading("1970-01-01").as_deref(), Some("Thursday, 1 January 1970"));
        for bad in ["2026-02-29", "2026-13-01", "2026-1-30", "30.11.2026", ""] {
            assert_eq!(parse_day(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_last_day_is_the_newest_written_one_before_today() {
        let mut undated = item("daily/notes.md", 1, "x", "open", None, None);
        undated.date = "2026-11-29".into();
        undated.date_source = "mtime".into();
        let items = vec![
            item("daily/2026-11-27.md", 1, "a", "open", None, None),
            item("daily/2026-11-28-meeting.md", 1, "b", "open", None, None),
            item("daily/2026-11-30.md", 1, "today", "open", None, None),
            undated,
        ];
        assert_eq!(last_day(&items, "2026-11-30").as_deref(), Some("2026-11-28"));
        assert_eq!(last_day(&items, "2026-11-27"), None);
    }

    #[test]
    fn carry_takes_open_tasks_of_every_note_of_the_day_and_promotes_orphans() {
        let items = vec![
            item("daily/2026-11-28.md", 6, "Send offer", "open", Some("t-7f3a"), None),
            item("daily/2026-11-28.md", 7, "Check prices", "open", Some("t-7f3b"), Some(6)),
            item("daily/2026-11-28.md", 8, "Book room", "done", None, None),
            item("daily/2026-11-28.md", 9, "Ask Bo", "open", None, Some(8)),
            item("daily/2026-11-28-meeting.md", 3, "Call Anna", "open", None, None),
            item("daily/2026-11-28-meeting.md", 4, "Send offer", "open", Some("t-7f3a"), None),
            item("daily/2026-11-27.md", 1, "older", "open", None, None),
            item("daily/2026-11-28/sub.md", 1, "not a day note", "open", None, None),
        ];
        let carried = carry(&items, "2026-11-28");
        let shape: Vec<(&str, Option<&str>, usize)> =
            carried.iter().map(|c| (c.text.as_str(), c.anchor.as_deref(), c.depth)).collect();
        assert_eq!(
            shape,
            [
                ("Send offer", Some("t-7f3a"), 0),
                ("Check prices", Some("t-7f3b"), 1),
                ("Ask Bo", None, 0),
                ("Call Anna", None, 0),
            ]
        );
        assert_eq!(carried[3].source, "daily/2026-11-28-meeting.md");
    }

    #[test]
    fn minted_anchors_are_well_formed_and_avoid_taken_ones() {
        let mut taken = HashSet::new();
        for _ in 0..200 {
            let anchor = mint_anchor(&taken);
            assert_eq!(anchor.len(), 8);
            assert!(anchor.starts_with("t-"));
            assert!(anchor[2..].bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase()));
            assert!(taken.insert(anchor), "a duplicate was minted");
        }
    }

    #[test]
    fn todays_file_holds_the_fence_and_the_tasks() {
        let carried = vec![
            Carried { text: "Send offer".into(), anchor: Some("t-7f3a".into()), depth: 0, source: String::new(), line: 1 },
            Carried { text: "Check prices".into(), anchor: Some("t-7f3b".into()), depth: 1, source: String::new(), line: 2 },
        ];
        assert_eq!(
            render_today("2026-11-30", &carried).unwrap(),
            "---\ndate: 2026-11-30\n---\n# Monday, 30 November 2026\n\n## Today\n<!-- np:todo:start -->\n\
             - [ ] Send offer ^t-7f3a\n  - [ ] Check prices ^t-7f3b\n<!-- np:todo:end -->\n\n## Notes\n\n"
        );
        assert_eq!(
            render_today("2026-11-30", &[]).unwrap(),
            "---\ndate: 2026-11-30\n---\n# Monday, 30 November 2026\n\n## Today\n<!-- np:todo:start -->\n\
             <!-- np:todo:end -->\n\n## Notes\n\n"
        );
    }

    #[test]
    fn further_notes_get_a_free_name() {
        let taken = |rel: &str| rel == "daily/2026-11-30-standup.md" || rel == "daily/2026-11-30-2.md";
        assert_eq!(day_note_rel("2026-11-30", Some("Customer call!"), taken), "daily/2026-11-30-customer-call.md");
        assert_eq!(day_note_rel("2026-11-30", Some("Standup"), taken), "daily/2026-11-30-standup-2.md");
        assert_eq!(day_note_rel("2026-11-30", None, taken), "daily/2026-11-30-3.md");
        assert_eq!(
            render_day_note("2026-11-30", Some("Standup")).unwrap(),
            "---\ndate: 2026-11-30\n---\n# Standup — Monday, 30 November 2026\n\n"
        );
    }

    #[test]
    fn tagging_appends_the_anchor_and_keeps_line_endings() {
        let crlf = b"# Notes\r\n- [ ] Call Anna  \r\n- [ ] other\r\n";
        assert_eq!(
            tag_line(crlf, 2, "Call Anna", "t-abc123").unwrap(),
            b"# Notes\r\n- [ ] Call Anna ^t-abc123  \r\n- [ ] other\r\n".to_vec()
        );
        let lf = b"- [ ] Call Anna";
        assert_eq!(tag_line(lf, 1, "Call Anna", "t-abc123").unwrap(), b"- [ ] Call Anna ^t-abc123".to_vec());
        // A line that moved, or one already tagged, is left alone.
        assert_eq!(tag_line(crlf, 3, "Call Anna", "t-abc123"), None);
        assert_eq!(tag_line(b"- [ ] Call Anna ^t-zzzz\n", 1, "Call Anna", "t-abc123"), None);
        assert_eq!(tag_line(crlf, 9, "Call Anna", "t-abc123"), None);
    }

    #[test]
    fn ticking_flips_the_box_and_refuses_a_moved_line() {
        let note = b"- [ ] Send offer ^t-7f3a\r\n  - [X] Check prices\r\n";
        assert_eq!(
            tick(note, 1, "Send offer", true).unwrap().unwrap(),
            b"- [x] Send offer ^t-7f3a\r\n  - [X] Check prices\r\n".to_vec()
        );
        assert_eq!(
            tick(note, 2, "Check prices", false).unwrap().unwrap(),
            b"- [ ] Send offer ^t-7f3a\r\n  - [ ] Check prices\r\n".to_vec()
        );
        assert_eq!(tick(note, 2, "Check prices", true), Ok(None), "already done");
        assert_eq!(tick(note, 1, "Something else", true), Err(TickRefusal::Moved));
        assert_eq!(tick(b"plain text Send offer\n", 1, "Send offer", true), Err(TickRefusal::Moved));
        // `[x](link)`-style text later on the line does not matter; the first standing box is the one.
        assert_eq!(
            tick(b"- [ ] read [x] marks\n", 1, "read", true).unwrap().unwrap(),
            b"- [x] read [x] marks\n".to_vec()
        );
    }
}
