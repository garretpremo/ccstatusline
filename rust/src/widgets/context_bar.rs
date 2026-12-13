//! The `context-bar` widget: how full the context window is.

use serde_json::Value;

use super::tokens::{context_window_number, format_tokens, usage_count};
use super::{labeled, Context};
use crate::jsnum::to_fixed;
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};

const DEFAULT_CONTEXT_WINDOW_SIZE: f64 = 200_000.0;

/// A bar of `width` cells, the first `percent` of them filled.
///
/// ```text
/// bar(25.0, 10, '▓', '░') -> "▓▓▓░░░░░░░"
/// ```
pub fn bar(percent: f64, width: usize, filled: char, empty: char) -> String {
    bar_with_cursor(percent, width, filled, empty, None)
}

/// [`bar`] with one cell replaced by a cursor at `cursor_percent` of its width.
pub fn bar_with_cursor(percent: f64, width: usize, filled: char, empty: char, cursor_percent: Option<f64>) -> String {
    let clamped = percent.clamp(0.0, 100.0);
    // Math.round: halves go up.
    let filled_cells = ((clamped / 100.0) * width as f64 + 0.5).floor() as usize;
    let cursor_cell = cursor_percent.map(|cursor| (((cursor.clamp(0.0, 100.0) / 100.0) * width as f64).floor() as usize).min(width - 1));
    (0..width)
        .map(|cell| match cursor_cell {
            Some(cursor) if cursor == cell => '\u{2502}',
            _ if cell < filled_cells => filled,
            _ => empty,
        })
        .collect()
}

/// Tokens the payload says are in context: the current usage (without output
/// tokens), else what the used percentage implies.
fn context_length_from_payload(context: &Context<'_>) -> Option<f64> {
    let window = context.status.section("context_window")?;
    match window.get("current_usage") {
        Some(Value::Number(number)) => number.as_f64().filter(|value| value.is_finite()).map(|value| value.max(0.0)),
        Some(Value::Object(usage)) => {
            Some(usage_count(usage, "input_tokens") + usage_count(usage, "cache_creation_input_tokens") + usage_count(usage, "cache_read_input_tokens"))
        }
        _ => None,
    }
    .or_else(|| {
        let size = context_window_number(context, "context_window_size").filter(|size| *size > 0.0)?;
        Some(context_window_number(context, "used_percentage")? / 100.0 * size)
    })
}

/// Tokens in context: what the payload says, else what the transcript's
/// latest usage adds up to. `None` when neither source exists.
pub(super) fn context_length(context: &Context<'_>) -> Fast<Option<f64>> {
    match context_length_from_payload(context) {
        Some(used) => Ok(Some(used)),
        None => Ok(context.analysis()?.map(|analysis| analysis.tokens.context_length)),
    }
}

/// The context window size: always above zero.
pub(super) fn max_tokens(context: &Context<'_>) -> Fast<f64> {
    if context.env.vars.contains_key("CCSTATUSLINE_CONTEXT_WINDOW_SIZE") || context.env.vars.contains_key("CCSTATUSLINE_CONTEXT_SIZE_FALLBACK") {
        return unsupported("context window size override");
    }
    if let Some(size) = context_window_number(context, "context_window_size").filter(|size| *size > 0.0) {
        return Ok(size);
    }
    if context.status.has_model_identifier() {
        // The original reads a size such as "(1M context)" out of the model name.
        return unsupported("context window size from the model name");
    }
    Ok(DEFAULT_CONTEXT_WINDOW_SIZE)
}

/// Renders the widget.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let total = max_tokens(context)?;
    let Some(used) = context_length(context)?.filter(|_| total > 0.0) else {
        return Ok(None);
    };
    let percent = (used / total * 100.0).clamp(0.0, 100.0);
    let figures = format!("{}/{} ({}%)", format_tokens(used, 0)?, format_tokens(total, 0)?, to_fixed(percent, 0));
    let display = match item.meta("display") {
        Some("slider-only") => bar(percent, 10, '\u{2593}', '\u{2591}'),
        Some("slider") => format!("{} {figures}", bar(percent, 10, '\u{2593}', '\u{2591}')),
        Some("line") => format!("{} {figures}", bar(percent, 16, '\u{2501}', '\u{2500}')),
        Some("progress") => format!("[{}] {figures}", bar(percent, 32, '\u{2588}', '\u{2591}')),
        _ => format!("[{}] {figures}", bar(percent, 16, '\u{2588}', '\u{2591}')),
    };
    Ok(Some(labeled(item, "Context: ", &display)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{env, render_with};

    fn render(extra: &str, payload: &str) -> Fast<Option<String>> {
        render_with(&format!(r#"{{"id":"1","type":"context-bar"{extra}}}"#), payload, &env())
    }

    #[test]
    fn bars_round_half_up() {
        assert_eq!(bar(25.0, 10, '#', '.'), "###.......");
        assert_eq!(bar(24.9, 10, '#', '.'), "##........");
        assert_eq!(bar(150.0, 4, '#', '.'), "####");
        assert_eq!(bar(-5.0, 4, '#', '.'), "....");
        assert_eq!(bar_with_cursor(50.0, 4, '#', '.', Some(0.0)), "\u{2502}#..");
        assert_eq!(bar_with_cursor(50.0, 4, '#', '.', Some(100.0)), "##.\u{2502}");
        assert_eq!(bar_with_cursor(50.0, 4, '#', '.', Some(60.0)), "##\u{2502}.");
    }

    #[test]
    fn display_modes() {
        let payload =
            r#"{"context_window":{"context_window_size":200000,"current_usage":{"input_tokens":1000,"cache_read_input_tokens":49000,"output_tokens":9999}}}"#;
        assert_eq!(render("", payload).unwrap().unwrap(), "Context: [\u{2588}\u{2588}\u{2588}\u{2588}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}] 50k/200k (25%)");
        assert_eq!(
            render(r#","rawValue":true,"metadata":{"display":"slider-only"}"#, payload).unwrap().unwrap(),
            "\u{2593}\u{2593}\u{2593}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}"
        );
        assert!(render(r#","metadata":{"display":"slider"}"#, payload).unwrap().unwrap().ends_with(" 50k/200k (25%)"));
        assert!(render(r#","metadata":{"display":"line"}"#, payload).unwrap().unwrap().starts_with("Context: \u{2501}\u{2501}\u{2501}\u{2501}\u{2500}"));
        assert_eq!(render(r#","metadata":{"display":"progress"}"#, payload).unwrap().unwrap().chars().filter(|c| *c == '\u{2588}').count(), 8);
    }

    #[test]
    fn sources_of_the_used_count() {
        assert!(render("", r#"{"context_window":{"context_window_size":1000000,"current_usage":420000}}"#).unwrap().unwrap().ends_with("420k/1.0M (42%)"));
        assert!(render("", r#"{"context_window":{"context_window_size":200000,"used_percentage":12.5}}"#).unwrap().unwrap().ends_with("25k/200k (13%)"));
        assert_eq!(render("", r#"{"context_window":{"context_window_size":200000}}"#).unwrap(), None);
        assert_eq!(render("", "{}").unwrap(), None);
        assert!(render("", r#"{"model":"opus","context_window":{"current_usage":5}}"#).is_err());
        assert!(render("", r#"{"context_window":{"current_usage":5}}"#).unwrap().unwrap().ends_with("5/200k (0%)"));
        let mut overridden = env();
        overridden.vars.insert("CCSTATUSLINE_CONTEXT_WINDOW_SIZE".into(), "1m".into());
        assert!(render_with(r#"{"id":"1","type":"context-bar"}"#, "{}", &overridden).is_err());
    }
}
