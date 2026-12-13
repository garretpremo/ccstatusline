//! Reading the session transcript: token totals, compaction counts and the
//! time of the last response.
//!
//! The original parses every line of the transcript on every render. Here a
//! line is parsed only when it can matter (it mentions `"usage"` or a
//! compaction boundary) and parsing keeps only the fields that are read.

pub mod effort;
pub mod record;
pub mod reference;
pub mod time;

use std::collections::HashMap;

use memchr::memmem;

use crate::unsupported::{unsupported, Fast};
use record::{Record, StopReason, Timestamp, Usage};

/// Token totals for a session.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Tokens {
    /// Fresh input tokens.
    pub input: f64,
    /// Output tokens.
    pub output: f64,
    /// Cache read plus cache creation tokens.
    pub cached: f64,
    /// Tokens served from the cache.
    pub cache_read: f64,
    /// Tokens written to the cache.
    pub cache_creation: f64,
    /// Input, output and cached together.
    pub total: f64,
    /// Tokens the next turn re-reads.
    pub context_length: f64,
}

/// Context compactions in a session.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Compaction {
    /// Number of compactions.
    pub count: u64,
    /// Triggered automatically.
    pub auto: u64,
    /// Triggered by the user.
    pub manual: u64,
    /// Trigger not recorded.
    pub unknown: u64,
    /// Tokens the compactions freed.
    pub tokens_reclaimed: f64,
}

/// What a scan should work out beyond tokens and compactions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// The span between the first and last timestamped record.
    pub session_duration: bool,
    /// The effort level the transcript last set.
    pub effort: bool,
}

/// The result of scanning a transcript.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Analysis {
    /// Token totals.
    pub tokens: Tokens,
    /// Compaction counts.
    pub compaction: Compaction,
    /// Session length such as `1hr 5m`, when asked for and known.
    pub session_duration: Option<String>,
    /// The effort level last set by `/effort` or `/model`, as written, when asked for.
    pub effort: Option<String>,
}

/// Which line parser a scan uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parser {
    /// Skip lines that cannot matter and keep only the fields read.
    Selective,
    /// Parse every line into a full document, as the original does.
    Reference,
}

#[derive(Debug, Clone)]
struct Entry {
    usage: Usage,
    stop_reason: StopReason,
    timestamp_ms: Option<i64>,
    is_main_chain: bool,
    message_id: Option<String>,
}

#[derive(Debug, Default)]
struct Totals {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_creation: f64,
    recent_main: Option<(i64, Usage)>,
    recent_post_compaction: Option<(i64, Usage)>,
}

#[derive(Debug, Default)]
struct TokenState {
    totals: Totals,
    has_stop_reason_field: bool,
    counted_output: HashMap<String, f64>,
    last_entry: Option<Entry>,
    saw_boundary: bool,
    boundary_after_last_usage: bool,
    last_boundary_post_tokens: Option<f64>,
}

impl TokenState {
    fn add(&mut self, entry: &Entry, include_post_compaction: bool) {
        let usage = entry.usage;
        self.totals.input += usage.input;
        self.totals.output += usage.output;
        self.totals.cache_read += usage.read;
        self.totals.cache_creation += usage.creation;
        let (true, Some(timestamp)) = (entry.is_main_chain, entry.timestamp_ms) else {
            return;
        };
        if self.totals.recent_main.is_none_or(|(latest, _)| timestamp > latest) {
            self.totals.recent_main = Some((timestamp, usage));
        }
        if include_post_compaction && self.totals.recent_post_compaction.is_none_or(|(latest, _)| timestamp > latest) {
            self.totals.recent_post_compaction = Some((timestamp, usage));
        }
    }

    /// Counts a message once even when its content blocks are logged as
    /// several records: a repeat only adds output beyond what was counted.
    fn add_once(&mut self, entry: &Entry, include_post_compaction: bool) {
        if let Some(id) = &entry.message_id {
            if let Some(counted) = self.counted_output.get_mut(id) {
                let delta = entry.usage.output - *counted;
                if delta > 0.0 {
                    *counted = entry.usage.output;
                    self.totals.output += delta;
                }
                return;
            }
            self.counted_output.insert(id.clone(), entry.usage.output);
        }
        self.add(entry, include_post_compaction);
    }

    fn collect(&mut self, record: &Record, timestamp_ms: Option<i64>) {
        let is_boundary = record.is_compact_boundary();
        if is_boundary {
            self.saw_boundary = true;
            self.boundary_after_last_usage = true;
            let post = record.compact_meta.as_ref().and_then(|meta| meta.post_tokens);
            self.last_boundary_post_tokens = post.filter(|tokens| tokens.is_finite()).map(|tokens| tokens.max(0.0));
            self.totals.recent_post_compaction = None;
        }
        let Some((message, usage)) = record.message.as_ref().and_then(|message| message.usage.map(|usage| (message, usage))) else {
            return;
        };
        let entry = Entry {
            usage,
            stop_reason: message.stop_reason,
            timestamp_ms,
            is_main_chain: !record.is_sidechain && !record.is_api_error,
            message_id: message.id.clone(),
        };
        if entry.stop_reason != StopReason::Absent && !self.has_stop_reason_field {
            self.has_stop_reason_field = true;
            self.totals = Totals::default();
            self.counted_output.clear();
        }
        if !self.has_stop_reason_field || entry.stop_reason == StopReason::Truthy {
            self.add_once(&entry, !is_boundary);
        }
        self.last_entry = Some(entry);
        self.boundary_after_last_usage = is_boundary;
    }

    fn finish(mut self) -> Tokens {
        if let Some(last) = self.last_entry.take().filter(|last| self.has_stop_reason_field && last.stop_reason == StopReason::Null) {
            let include_post_compaction = !self.boundary_after_last_usage;
            self.add_once(&last, include_post_compaction);
        }
        let context = |usage: Option<(i64, Usage)>| usage.map(|(_, usage)| usage.input + usage.creation + usage.read);
        let context_length = if self.saw_boundary {
            context(self.totals.recent_post_compaction).or(self.last_boundary_post_tokens).unwrap_or(0.0)
        } else {
            context(self.totals.recent_main).unwrap_or(0.0)
        };
        let cached = self.totals.cache_read + self.totals.cache_creation;
        Tokens {
            input: self.totals.input,
            output: self.totals.output,
            cached,
            cache_read: self.totals.cache_read,
            cache_creation: self.totals.cache_creation,
            total: self.totals.input + self.totals.output + cached,
            context_length,
        }
    }
}

fn collect_compaction(stats: &mut Compaction, record: &Record) {
    if !record.is_compact_boundary() {
        return;
    }
    stats.count += 1;
    let meta = record.compact_meta.as_ref();
    match meta.and_then(|meta| meta.trigger.as_deref()) {
        Some("auto") => stats.auto += 1,
        Some("manual") => stats.manual += 1,
        _ => stats.unknown += 1,
    }
    if let Some((pre, post)) = meta.and_then(|meta| meta.pre_tokens.zip(meta.post_tokens)) {
        let reclaimed = pre - post;
        if reclaimed.is_finite() {
            stats.tokens_reclaimed += reclaimed.max(0.0);
        }
    }
}

/// `1hr 5m`-style length of the span between two timestamps.
fn format_session_duration(first_ms: i64, last_ms: i64) -> String {
    let total_minutes = (last_ms - first_ms).div_euclid(60_000);
    let (hours, minutes) = (total_minutes / 60, total_minutes % 60);
    match (total_minutes < 1, hours, minutes) {
        (true, _, _) => "<1m".to_string(),
        (_, 0, minutes) => format!("{minutes}m"),
        (_, hours, 0) => format!("{hours}hr"),
        (_, hours, minutes) => format!("{hours}hr {minutes}m"),
    }
}

const BYTE_ORDER_MARK: &[u8] = b"\xef\xbb\xbf";

/// Start and end of the line holding byte `offset` (the end excludes the LF).
fn line_bounds(bytes: &[u8], offset: usize) -> (usize, usize) {
    let start = memchr::memrchr(b'\n', &bytes[..offset]).map_or(0, |newline| newline + 1);
    let end = memchr::memchr(b'\n', &bytes[offset..]).map_or(bytes.len(), |newline| offset + newline);
    (start, end)
}

/// A line's content as the original reads it: without a byte-order mark at
/// the start of the file or a trailing CR.
fn content(bytes: &[u8], (start, end): (usize, usize)) -> &[u8] {
    let line = &bytes[start..end];
    let line = if start == 0 { line.strip_prefix(BYTE_ORDER_MARK).unwrap_or(line) } else { line };
    line.strip_suffix(b"\r").unwrap_or(line)
}

/// Every non-empty line, in order.
fn all_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        let bounds = line_bounds(bytes, start);
        lines.push(content(bytes, bounds));
        start = bounds.1 + 1;
    }
    lines.retain(|line| !line.is_empty());
    lines
}

/// The non-empty lines that hold any of `markers`, in order, each once. Other
/// lines are never looked at beyond the search itself.
fn lines_with<'a>(bytes: &'a [u8], markers: &[&[u8]]) -> Vec<&'a [u8]> {
    let mut found: Vec<(usize, usize)> = Vec::new();
    for marker in markers {
        let mut searched_to = 0;
        for hit in memmem::find_iter(bytes, marker) {
            if hit >= searched_to {
                let bounds = line_bounds(bytes, hit);
                found.push(bounds);
                searched_to = bounds.1;
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found.into_iter().map(|bounds| content(bytes, bounds)).filter(|line| !line.is_empty()).collect()
}

/// Parses one line. `Ok(None)` for a line cut short, which no parser accepts.
fn parse_line(line: &[u8], parser: Parser) -> Fast<Option<Record>> {
    let parsed = match parser {
        // Bytes the parser skips are not decoded: the original turns invalid
        // UTF-8 inside a skipped string into replacement characters, which
        // changes nothing it reads.
        Parser::Selective => record::parse(line),
        Parser::Reference => match std::str::from_utf8(line) {
            Ok(text) => reference::parse_reference(text),
            Err(_) => return unsupported("transcript line is not UTF-8"),
        },
    };
    match parsed {
        Ok(record) => Ok(Some(record)),
        Err(error) if error.is_eof() => Ok(None),
        Err(_) => unsupported("transcript line this port cannot judge"),
    }
}

fn timestamp_ms(record: &Record) -> Fast<Option<i64>> {
    match &record.timestamp {
        Timestamp::None => Ok(None),
        Timestamp::Text(text) => match time::parse_iso_utc_ms(text) {
            Some(timestamp) => Ok(Some(timestamp)),
            None => unsupported("transcript timestamp in an unexpected form"),
        },
        Timestamp::Other => unsupported("transcript timestamp is not a string"),
    }
}

/// Scans transcript bytes.
///
/// ```
/// use ccstatusline_rust::transcript::{analyze, Options, Parser};
/// let line = br#"{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","message":{"id":"m1","stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100}}}"#;
/// let analysis = analyze(line, Options::default(), Parser::Selective).unwrap();
/// assert_eq!((analysis.tokens.input, analysis.tokens.output, analysis.tokens.cached), (10.0, 5.0, 100.0));
/// assert_eq!(analysis.tokens.context_length, 110.0);
/// ```
pub fn analyze(bytes: &[u8], options: Options, parser: Parser) -> Fast<Analysis> {
    let lines: Vec<&[u8]> = if parser == Parser::Reference || options.session_duration {
        all_lines(bytes)
    } else if options.effort {
        lines_with(bytes, &[b"\"usage\"", b"compact_boundary", b"local-command-stdout"])
    } else {
        lines_with(bytes, &[b"\"usage\"", b"compact_boundary"])
    };

    let mut tokens = TokenState::default();
    let mut compaction = Compaction::default();
    let mut span: Option<(i64, i64)> = None;
    let mut effort_level = None;
    for line in lines {
        let Some(record) = parse_line(line, parser)? else {
            continue;
        };
        if let Some(update) = record.message.as_ref().and_then(|message| message.effort_text.as_deref()).filter(|_| options.effort).and_then(effort::update) {
            effort_level = update;
        }
        let has_usage = record.message.as_ref().is_some_and(|message| message.usage.is_some());
        let timestamp = if options.session_duration || has_usage { timestamp_ms(&record)? } else { None };
        tokens.collect(&record, timestamp);
        collect_compaction(&mut compaction, &record);
        if let (true, Some(timestamp)) = (options.session_duration, timestamp) {
            span = Some((span.map_or(timestamp, |(first, _)| first), timestamp));
        }
    }
    Ok(Analysis { tokens: tokens.finish(), compaction, session_duration: span.map(|(first, last)| format_session_duration(first, last)), effort: effort_level })
}

/// When each response that counts as activity in a 5-hour block was logged:
/// rows of the main conversation with token counts, other than rejected requests.
pub fn activity_timestamps(bytes: &[u8]) -> Fast<Vec<i64>> {
    let mut timestamps = Vec::new();
    for line in lines_with(bytes, &[b"\"usage\""]) {
        let Some(record) = parse_line(line, Parser::Selective)? else {
            continue;
        };
        let has_counts = record.message.as_ref().and_then(|message| message.usage).is_some_and(|usage| usage.has_counts);
        if !has_counts || record.is_sidechain || record.is_api_error_exact {
            continue;
        }
        if let Timestamp::Text(text) = &record.timestamp {
            match time::parse_iso_utc_ms(text) {
                Some(timestamp) => timestamps.push(timestamp),
                None => return unsupported("transcript timestamp in an unexpected form"),
            }
        }
    }
    Ok(timestamps)
}

/// When the session's last real response was logged: the newest `assistant`
/// record that is neither an API error nor synthetic and carries a timestamp.
pub fn last_response_ms(bytes: &[u8]) -> Fast<Option<i64>> {
    let mut before = bytes.len();
    for hit in memmem::rfind_iter(bytes, b"\"assistant\"") {
        if hit >= before {
            continue;
        }
        let bounds = line_bounds(bytes, hit);
        before = bounds.0;
        let Some(record) = parse_line(content(bytes, bounds), Parser::Selective)? else {
            continue;
        };
        let is_response =
            record.kind.as_deref() == Some("assistant") && !record.is_api_error_exact && !record.message.as_ref().is_some_and(|message| message.is_synthetic);
        if !is_response {
            continue;
        }
        if let Timestamp::Text(text) = &record.timestamp {
            return match time::parse_iso_utc_ms(text) {
                Some(timestamp) => Ok(Some(timestamp)),
                None => unsupported("transcript timestamp in an unexpected form"),
            };
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A1: &str = r#"{"type":"assistant","timestamp":"2026-01-01T00:00:10.000Z","message":{"id":"a","stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":1}}}"#;
    const A2: &str = r#"{"type":"assistant","timestamp":"2026-01-01T01:30:10.000Z","message":{"id":"b","stop_reason":"end_turn","usage":{"input_tokens":2,"output_tokens":3}}}"#;
    const USER: &str = r#"{"type":"user","timestamp":"2026-01-01T00:00:00.000Z","message":{"content":"hello"}}"#;
    const BOUNDARY: &str = r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":900,"postTokens":100}}"#;

    fn both(text: &str, options: Options) -> Analysis {
        let selective = analyze(text.as_bytes(), options, Parser::Selective).unwrap();
        assert_eq!(selective, analyze(text.as_bytes(), options, Parser::Reference).unwrap());
        selective
    }

    #[test]
    fn lines_are_split_like_the_original() {
        let text = format!("\u{feff}{A1}\r\n\n{USER}\n{A2}");
        let bytes = text.as_bytes();
        assert_eq!(all_lines(bytes), vec![A1.as_bytes(), USER.as_bytes(), A2.as_bytes()]);
        assert_eq!(lines_with(bytes, &[b"\"usage\"", b"input_tokens"]), vec![A1.as_bytes(), A2.as_bytes()]);
        assert_eq!(lines_with(bytes, &[b"hello"]), vec![USER.as_bytes()]);
        assert!(lines_with(b"\n\n", &[b"\n"]).is_empty());
        assert!(all_lines(b"").is_empty());
    }

    #[test]
    fn totals_durations_and_compactions() {
        let text = [USER, A1, BOUNDARY, A2].join("\n");
        let analysis = both(&text, Options { session_duration: true, effort: false });
        assert_eq!(
            analysis.tokens,
            Tokens { input: 12.0, output: 8.0, cached: 101.0, cache_read: 100.0, cache_creation: 1.0, total: 121.0, context_length: 2.0 }
        );
        assert_eq!(analysis.compaction, Compaction { count: 1, auto: 1, manual: 0, unknown: 0, tokens_reclaimed: 800.0 });
        assert_eq!(analysis.session_duration.as_deref(), Some("1hr 30m"));
        assert_eq!(both(USER, Options { session_duration: true, effort: false }).session_duration.as_deref(), Some("<1m"));
        assert_eq!(both("", Options::default()), Analysis::default());
        assert_eq!(format_session_duration(0, 3_600_000), "1hr");
        assert_eq!(format_session_duration(0, 300_000), "5m");
    }

    #[test]
    fn lines_this_port_cannot_judge_decline() {
        let cut = &A1[..A1.len() - 20];
        assert_eq!(both(&format!("{A1}\n{cut}"), Options::default()).tokens.input, 10.0);
        assert!(analyze(b"{\"usage\" nonsense}", Options::default(), Parser::Selective).is_err());
        assert!(analyze(b"\xff{\"usage\":1}", Options::default(), Parser::Reference).is_err());
        let odd_time = A1.replace("2026-01-01T00:00:10.000Z", "yesterday");
        assert!(analyze(odd_time.as_bytes(), Options::default(), Parser::Selective).is_err());
        let numeric_time = A1.replace("\"2026-01-01T00:00:10.000Z\"", "5");
        assert!(analyze(numeric_time.as_bytes(), Options::default(), Parser::Selective).is_err());
        let effort = r#"{"message":{"content":"<local-command-stdout>Set model to x"}}"#;
        assert_eq!(analyze(effort.as_bytes(), Options { session_duration: false, effort: true }, Parser::Selective).unwrap().effort, None);
        let set = r#"{"message":{"content":"<local-command-stdout>Set effort level to xhigh"}}"#;
        let both = format!("{set}\n{effort}\n{set}");
        assert_eq!(analyze(both.as_bytes(), Options { session_duration: false, effort: true }, Parser::Selective).unwrap().effort.as_deref(), Some("xhigh"));
        assert_eq!(analyze(both.as_bytes(), Options { session_duration: true, effort: true }, Parser::Reference).unwrap().effort.as_deref(), Some("xhigh"));
        assert_eq!(analyze(both.as_bytes(), Options::default(), Parser::Selective).unwrap().effort, None);
        assert!(analyze(effort.as_bytes(), Options::default(), Parser::Selective).is_ok());
    }

    #[test]
    fn last_response_skips_errors_and_synthetic_messages() {
        let synthetic = r#"{"type":"assistant","timestamp":"2026-01-01T03:00:00.000Z","message":{"model":"<synthetic>"}}"#;
        let api_error = r#"{"type":"assistant","timestamp":"2026-01-01T04:00:00.000Z","isApiErrorMessage":true}"#;
        let untimed = r#"{"type":"assistant","note":"\"assistant\" twice"}"#;
        let text = [A1, USER, A2, synthetic, api_error, untimed].join("\n");
        assert_eq!(last_response_ms(text.as_bytes()).unwrap(), time::parse_iso_utc_ms("2026-01-01T01:30:10.000Z"));
        assert_eq!(last_response_ms(USER.as_bytes()).unwrap(), None);
        assert_eq!(last_response_ms(b"").unwrap(), None);
        let odd = A1.replace("2026-01-01T00:00:10.000Z", "someday");
        assert!(last_response_ms(odd.as_bytes()).is_err());
    }
}
