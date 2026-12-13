//! The `cache-read` and `cache-write` widgets: prompt tokens served from the
//! cache or written to it, each with its share of the whole prompt.

use serde_json::Value;

use super::tokens::{format_tokens, usage_count};
use super::{labeled, Context};
use crate::jsnum::to_fixed;
use crate::settings::Item;
use crate::unsupported::Fast;

/// The prompt tokens of one scope, by how the cache treated them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Prompt {
    read: f64,
    creation: f64,
    input: f64,
}

/// The last turn's prompt: the payload's `current_usage`, when it is an object.
fn turn(context: &Context<'_>) -> Option<Prompt> {
    let Value::Object(usage) = context.status.section("context_window")?.get("current_usage")? else {
        return None;
    };
    Some(Prompt {
        read: usage_count(usage, "cache_read_input_tokens"),
        creation: usage_count(usage, "cache_creation_input_tokens"),
        input: usage_count(usage, "input_tokens"),
    })
}

/// The whole session's prompt, from the transcript.
fn session(context: &Context<'_>) -> Fast<Option<Prompt>> {
    let tokens = context.analysis()?.map(|analysis| analysis.tokens);
    Ok(tokens.map(|tokens| Prompt { read: tokens.cache_read, creation: tokens.cache_creation, input: tokens.input }))
}

/// Renders either widget, such as `Cache Read: 88.0k (84.5%)`. The share is
/// left out when the prompt is empty, and the value is `n/a` when the scope
/// has no data. `metadata.cacheScopeSession` picks the session over the turn.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let is_read = item.kind == "cache-read";
    let label = if is_read { "Cache Read: " } else { "Cache Write: " };
    let hide_empty = item.hides("empty");
    let prompt = if item.flag("cacheScopeSession") { session(context)? } else { turn(context) };
    let Some(prompt) = prompt else {
        return Ok((!hide_empty).then(|| labeled(item, label, "n/a")));
    };
    let count = if is_read { prompt.read } else { prompt.creation };
    if count == 0.0 && hide_empty {
        return Ok(None);
    }
    let mut value = format_tokens(count, 1)?;
    let whole = prompt.input + prompt.read + prompt.creation;
    if whole > 0.0 {
        value.push_str(&format!(" ({}%)", to_fixed(count / whole * 100.0, 1)));
    }
    Ok(Some(labeled(item, label, &value)))
}

#[cfg(test)]
mod tests {
    use crate::unsupported::Fast;
    use crate::widgets::testing::{env, render_with, transcript_file};

    fn render(kind: &str, extra: &str, payload: &str) -> Fast<Option<String>> {
        render_with(&format!(r#"{{"id":"1","type":"{kind}"{extra}}}"#), payload, &env())
    }

    #[test]
    fn turn_scope_reads_the_payload() {
        let payload = r#"{"context_window":{"current_usage":{"input_tokens":1200,"output_tokens":800,"cache_creation_input_tokens":3000,"cache_read_input_tokens":85000}}}"#;
        assert_eq!(render("cache-read", "", payload).unwrap().unwrap(), "Cache Read: 85.0k (95.3%)");
        assert_eq!(render("cache-write", "", payload).unwrap().unwrap(), "Cache Write: 3.0k (3.4%)");
        assert_eq!(render("cache-read", r#","rawValue":true"#, payload).unwrap().unwrap(), "85.0k (95.3%)");
        assert_eq!(render("cache-write", r#","metadata":{"label":"W ","cacheScopeSession":"false"}"#, payload).unwrap().unwrap(), "W 3.0k (3.4%)");

        let empty = r#"{"context_window":{"current_usage":{"input_tokens":0}}}"#;
        assert_eq!(render("cache-read", "", empty).unwrap().unwrap(), "Cache Read: 0");
        assert_eq!(render("cache-read", r#","metadata":{"hide":"empty"}"#, empty).unwrap(), None);
        let no_write = r#"{"context_window":{"current_usage":{"input_tokens":5,"cache_read_input_tokens":15}}}"#;
        assert_eq!(render("cache-write", "", no_write).unwrap().unwrap(), "Cache Write: 0 (0.0%)");
        assert_eq!(render("cache-write", r#","metadata":{"hide":"zero, empty"}"#, no_write).unwrap(), None);
        assert_eq!(render("cache-read", r#","metadata":{"hide":"empty"}"#, no_write).unwrap().unwrap(), "Cache Read: 15 (75.0%)");
    }

    #[test]
    fn a_scope_without_data_shows_no_figure() {
        for payload in ["{}", r#"{"context_window":{"current_usage":5000}}"#, r#"{"context_window":{"context_window_size":200000}}"#] {
            assert_eq!(render("cache-read", "", payload).unwrap().unwrap(), "Cache Read: n/a");
            assert_eq!(render("cache-write", r#","rawValue":true"#, payload).unwrap().unwrap(), "n/a");
            assert_eq!(render("cache-write", r#","metadata":{"hide":"empty"}"#, payload).unwrap(), None);
            assert_eq!(render("cache-read", r#","metadata":{"cacheScopeSession":"true"}"#, payload).unwrap().unwrap(), "Cache Read: n/a");
        }
    }

    #[test]
    fn session_scope_reads_the_transcript() {
        let path = transcript_file(
            "cache",
            &[
                r#"{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","message":{"id":"a","stop_reason":"end_turn","usage":{"input_tokens":1000,"output_tokens":300,"cache_read_input_tokens":6000,"cache_creation_input_tokens":1000}}}"#,
                r#"{"type":"assistant","timestamp":"2026-01-01T00:01:00.000Z","message":{"id":"b","stop_reason":"end_turn","usage":{"input_tokens":1000,"output_tokens":300,"cache_read_input_tokens":10000,"cache_creation_input_tokens":1000}}}"#,
            ],
        );
        let payload = format!(r#"{{"transcript_path":"{path}","context_window":{{"current_usage":{{"cache_read_input_tokens":7}}}}}}"#);
        let session = r#","metadata":{"cacheScopeSession":"true"}"#;
        assert_eq!(render("cache-read", session, &payload).unwrap().unwrap(), "Cache Read: 16.0k (80.0%)");
        assert_eq!(render("cache-write", session, &payload).unwrap().unwrap(), "Cache Write: 2.0k (10.0%)");
        assert_eq!(render("cache-read", "", &payload).unwrap().unwrap(), "Cache Read: 7 (100.0%)");
        std::fs::remove_file(&path).unwrap();
    }
}
