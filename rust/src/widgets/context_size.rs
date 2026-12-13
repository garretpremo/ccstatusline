//! The `context-length` and `context-window` widgets: the tokens in context
//! and the size of the window they fill, each as a plain count.

use super::context_bar::{context_length, max_tokens};
use super::tokens::format_tokens;
use super::{labeled, Context};
use crate::settings::Item;
use crate::unsupported::Fast;

/// Renders `context-length`: the tokens the next turn re-reads.
pub fn length(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let Some(used) = context_length(context)? else {
        return Ok(None);
    };
    Ok(Some(labeled(item, "Ctx: ", &format_tokens(used, 1)?)))
}

/// Renders `context-window`: the size of the model's context window.
pub fn window(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    Ok(Some(labeled(item, "Win: ", &format_tokens(max_tokens(context)?, 1)?)))
}

#[cfg(test)]
mod tests {
    use crate::unsupported::Fast;
    use crate::widgets::testing::{env, render_with, transcript_file};

    fn render(kind: &str, extra: &str, payload: &str) -> Fast<Option<String>> {
        render_with(&format!(r#"{{"id":"1","type":"{kind}"{extra}}}"#), payload, &env())
    }

    #[test]
    fn length_reads_the_payload_then_the_transcript() {
        let object = r#"{"context_window":{"context_window_size":200000,"current_usage":{"input_tokens":1000,"cache_read_input_tokens":49000,"cache_creation_input_tokens":2000,"output_tokens":9999}}}"#;
        assert_eq!(render("context-length", "", object).unwrap().unwrap(), "Ctx: 52.0k");
        assert_eq!(render("context-length", r#","rawValue":true"#, object).unwrap().unwrap(), "52.0k");
        assert_eq!(render("context-length", r#","metadata":{"label":"C="}"#, object).unwrap().unwrap(), "C=52.0k");
        assert_eq!(render("context-length", "", r#"{"context_window":{"current_usage":999}}"#).unwrap().unwrap(), "Ctx: 999");
        assert_eq!(render("context-length", "", r#"{"context_window":{"context_window_size":2000000,"used_percentage":60}}"#).unwrap().unwrap(), "Ctx: 1.2M");
        assert_eq!(render("context-length", "", r#"{"context_window":{"context_window_size":200000}}"#).unwrap(), None);
        assert_eq!(render("context-length", "", "{}").unwrap(), None);
        // A fraction below 1000 prints as JavaScript writes it, which only the original does.
        assert!(render("context-length", "", r#"{"context_window":{"context_window_size":1000,"used_percentage":12.55}}"#).is_err());

        let path = transcript_file(
            "context-length",
            &[
                r#"{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","message":{"id":"a","stop_reason":"end_turn","usage":{"input_tokens":1200,"output_tokens":300,"cache_read_input_tokens":5000,"cache_creation_input_tokens":40}}}"#,
            ],
        );
        let payload = format!(r#"{{"transcript_path":"{path}"}}"#);
        assert_eq!(render("context-length", "", &payload).unwrap().unwrap(), "Ctx: 6.2k");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn window_reads_the_payload_then_the_default() {
        assert_eq!(render("context-window", "", r#"{"context_window":{"context_window_size":200000}}"#).unwrap().unwrap(), "Win: 200.0k");
        assert_eq!(render("context-window", r#","rawValue":true"#, r#"{"context_window":{"context_window_size":1000000}}"#).unwrap().unwrap(), "1.0M");
        assert_eq!(render("context-window", "", "{}").unwrap().unwrap(), "Win: 200.0k");
        assert_eq!(render("context-window", "", r#"{"context_window":{"context_window_size":0}}"#).unwrap().unwrap(), "Win: 200.0k");
        // The original reads a size out of the model name.
        assert!(render("context-window", "", r#"{"model":"opus"}"#).is_err());
        assert!(render("context-window", "", r#"{"model":"opus","context_window":{"context_window_size":200000}}"#).is_ok());
    }
}
