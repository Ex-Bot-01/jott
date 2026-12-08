//! The facts the local tools hand the model that are computed here rather than asked of np: what time it is where the
//! person sits, and what a note looks like without reading all of it.

use serde_json::{json, Value};

/// The person's clock, as the window reports it with each question. Core has no time-zone database, and the window
/// already knows the answer, so it says it rather than core guessing from the system.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTime {
    /// Minutes east of UTC, e.g. 60 for Central European Time.
    pub offset_minutes: i32,
    /// The zone's name, e.g. `Europe/Berlin`. Empty when the window could not say.
    #[serde(default)]
    pub zone: String,
}

impl Default for LocalTime {
    fn default() -> Self {
        Self { offset_minutes: 0, zone: "UTC".to_string() }
    }
}

/// A moment on the person's wall clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Civil {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// 0 is Monday.
    pub weekday: u32,
    pub days_since_epoch: i64,
}

impl LocalTime {
    /// `ms` since the Unix epoch, on this clock.
    pub fn civil(&self, ms: i64) -> Civil {
        let local = ms.div_euclid(1000) + i64::from(self.offset_minutes) * 60;
        let days = local.div_euclid(86_400);
        let secs = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Civil {
            year,
            month,
            day,
            hour: (secs / 3600) as u32,
            minute: (secs % 3600 / 60) as u32,
            // 1970-01-01 was a Thursday.
            weekday: (days + 3).rem_euclid(7) as u32,
            days_since_epoch: days,
        }
    }

    pub fn offset_words(&self) -> String {
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let abs = self.offset_minutes.unsigned_abs();
        format!("{sign}{:02}:{:02}", abs / 60, abs % 60)
    }

    /// `2026-12-04 09:15`, for a note's last change.
    pub fn stamp(&self, ms: i64) -> String {
        let c = self.civil(ms);
        format!("{:04}-{:02}-{:02} {:02}:{:02}", c.year, c.month, c.day, c.hour, c.minute)
    }

    /// What `current_time` answers.
    pub fn now_json(&self, ms: i64) -> Value {
        let c = self.civil(ms);
        json!({
            "date": format!("{:04}-{:02}-{:02}", c.year, c.month, c.day),
            "time": format!("{:02}:{:02}", c.hour, c.minute),
            "weekday": WEEKDAYS[c.weekday as usize],
            "isoWeek": iso_week(c),
            "timeZone": if self.zone.is_empty() { "unknown" } else { self.zone.as_str() },
            "utcOffset": self.offset_words(),
        })
    }
}

const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// `ms` since the Unix epoch as an RFC 3339 instant in UTC, e.g. `2026-12-08T10:15:00Z`.
pub fn rfc3339_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (year, month, day) = civil_from_days(secs.div_euclid(86_400));
    let of_day = secs.rem_euclid(86_400);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", of_day / 3600, of_day % 3600 / 60, of_day % 60)
}

/// Howard Hinnant's `civil_from_days`: a day count since 1970-01-01 to a proleptic Gregorian date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The ISO 8601 week number: the week that holds the year's first Thursday is week 1.
fn iso_week(c: Civil) -> u32 {
    let thursday = c.days_since_epoch - i64::from(c.weekday) + 3;
    let (year, _, _) = civil_from_days(thursday);
    let jan1 = days_from_civil(year, 1, 1);
    ((thursday - jan1) / 7 + 1) as u32
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// What a note looks like without its text: how long it is, and its headings, so the model can decide whether to read
/// it in full. Headings inside fenced code are not headings.
pub fn note_facts(text: &str) -> Value {
    let body = strip_front_matter(text);
    let mut headings = Vec::new();
    let mut in_fence = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || headings.len() >= 50 {
            continue;
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            headings.push(format!("{} {}", "#".repeat(hashes), trimmed[hashes..].trim()));
        }
    }
    json!({
        "characters": text.chars().count(),
        "words": body.split_whitespace().count(),
        "lines": text.lines().count(),
        "headings": headings,
    })
}

fn strip_front_matter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return text };
    match rest.find("\n---") {
        Some(end) => rest[end + 4..].trim_start_matches(['\r', '\n']),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wall_clock_follows_the_offset() {
        // 2026-12-04T23:30:00Z
        let ms = 1_796_427_000_000;
        let berlin = LocalTime { offset_minutes: 60, zone: "Europe/Berlin".into() };
        let now = berlin.now_json(ms);
        assert_eq!(now["date"], "2026-12-05", "half past midnight in Berlin is already the next day");
        assert_eq!(now["time"], "00:30");
        assert_eq!(now["weekday"], "Saturday");
        assert_eq!(now["utcOffset"], "+01:00");
        let utc = LocalTime::default().now_json(ms);
        assert_eq!((utc["date"].as_str(), utc["weekday"].as_str()), (Some("2026-12-04"), Some("Friday")));
        let newfoundland = LocalTime { offset_minutes: -210, zone: String::new() };
        assert_eq!(newfoundland.now_json(ms)["utcOffset"], "-03:30");
        assert_eq!(newfoundland.now_json(ms)["timeZone"], "unknown");
    }

    #[test]
    fn iso_weeks_cross_the_new_year() {
        let utc = LocalTime::default();
        let at = |y, m, d| days_from_civil(y, m, d) * 86_400_000;
        assert_eq!(utc.now_json(at(2026, 12, 4))["isoWeek"], 49);
        assert_eq!(utc.now_json(at(2027, 1, 1))["isoWeek"], 53, "1 January 2027 is a Friday in week 53 of 2026");
        assert_eq!(utc.now_json(at(2024, 12, 30))["isoWeek"], 1, "30 December 2024 is a Monday in week 1 of 2025");
        assert_eq!(civil_from_days(days_from_civil(2000, 2, 29)), (2000, 2, 29));
        assert_eq!(rfc3339_utc(1_796_427_000_000), "2026-12-04T23:30:00Z");
    }

    #[test]
    fn a_note_is_described_without_its_text() {
        let facts = note_facts("---\ntags: [a]\n---\n# Title\n\nSome words here.\n\n```\n# not a heading\n```\n## Part two\n#nope\n");
        assert_eq!(facts["headings"], json!(["# Title", "## Part two"]));
        assert_eq!(facts["words"], 15, "every whitespace-separated word below the front matter");
    }
}
