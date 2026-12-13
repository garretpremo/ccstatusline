//! The token count widgets (`tokens-input`, `tokens-output`, `tokens-cached`,
//! `tokens-total`) and the formatting they share with other widgets.

use serde_json::Value;

use super::{labeled, Context};
use crate::jsnum::to_fixed;
use crate::json::Object;
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};

/// Formats a token count as `842`, `15.2k` or `1.5M`. `k_decimals` is the
/// precision of the `k` range; the `M` range always shows one decimal.
///
/// Below 1000 the original prints the number as JavaScript writes it, which
/// this port matches only for whole numbers.
pub fn format_tokens(count: f64, k_decimals: usize) -> Fast<String> {
    if count >= 1_000_000.0 - 500.0 / 10f64.powi(i32::try_from(k_decimals).unwrap_or(0)) {
        Ok(format!("{}M", to_fixed(count / 1_000_000.0, 1)))
    } else if count >= 1000.0 {
        Ok(format!("{}k", to_fixed(count / 1000.0, k_decimals)))
    } else if count.fract() == 0.0 {
        Ok(format!("{count}"))
    } else {
        unsupported("fractional token count")
    }
}

/// A token count from a usage object: anything but a finite number counts as
/// zero, and a negative count as zero too.
pub fn usage_count(usage: &Object, key: &str) -> f64 {
    usage.get(key).and_then(Value::as_f64).filter(|count| count.is_finite()).map_or(0.0, |count| count.max(0.0))
}

/// A number from the payload's `context_window`, clamped to non-negative.
pub fn context_window_number(context: &Context<'_>, key: &str) -> Option<f64> {
    context.status.section_number("context_window", key).filter(|value| value.is_finite()).map(|value| value.max(0.0))
}

/// Renders one of the token count widgets.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let tokens = context.analysis()?.map(|analysis| analysis.tokens);
    let (label, count) = match item.kind.as_str() {
        "tokens-input" => ("In: ", tokens.map(|tokens| tokens.input).or_else(|| context_window_number(context, "total_input_tokens"))),
        "tokens-output" => ("Out: ", tokens.map(|tokens| tokens.output).or_else(|| context_window_number(context, "total_output_tokens"))),
        "tokens-cached" => ("Cached: ", tokens.map(|tokens| tokens.cached)),
        _ => ("Total: ", tokens.map(|tokens| tokens.total)),
    };
    let Some(count) = count else {
        return Ok(None);
    };
    if count == 0.0 && item.hides("zero") {
        return Ok(None);
    }
    Ok(Some(labeled(item, label, &format_tokens(count, 1)?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{env, render_with, transcript_file};

    #[test]
    fn counts_step_through_units() {
        assert_eq!(format_tokens(0.0, 1).unwrap(), "0");
        assert_eq!(format_tokens(999.0, 1).unwrap(), "999");
        assert_eq!(format_tokens(1000.0, 1).unwrap(), "1.0k");
        assert_eq!(format_tokens(15_250.0, 1).unwrap(), "15.3k");
        assert_eq!(format_tokens(999_949.0, 1).unwrap(), "999.9k");
        assert_eq!(format_tokens(999_950.0, 1).unwrap(), "1.0M");
        assert_eq!(format_tokens(999_499.0, 0).unwrap(), "999k");
        assert_eq!(format_tokens(999_500.0, 0).unwrap(), "1.0M");
        assert_eq!(format_tokens(1_534_000.0, 1).unwrap(), "1.5M");
        assert!(format_tokens(12.5, 1).is_err());
    }

    #[test]
    fn widgets_read_the_transcript_then_the_payload() {
        let path = transcript_file(
            "tokens",
            &[
                r#"{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","message":{"id":"a","stop_reason":"end_turn","usage":{"input_tokens":1200,"output_tokens":300,"cache_read_input_tokens":5000,"cache_creation_input_tokens":0}}}"#,
            ],
        );
        let payload = format!(r#"{{"transcript_path":"{path}","context_window":{{"total_input_tokens":7}}}}"#);
        let render = |kind: &str, extra: &str| render_with(&format!(r#"{{"id":"1","type":"{kind}"{extra}}}"#), &payload, &env()).unwrap();
        assert_eq!(render("tokens-input", "").as_deref(), Some("In: 1.2k"));
        assert_eq!(render("tokens-output", "").as_deref(), Some("Out: 300"));
        assert_eq!(render("tokens-cached", r#","rawValue":true"#).as_deref(), Some("5.0k"));
        assert_eq!(render("tokens-total", "").as_deref(), Some("Total: 6.5k"));
        std::fs::remove_file(&path).unwrap();

        let without = r#"{"context_window":{"total_input_tokens":7,"total_output_tokens":0}}"#;
        assert_eq!(render_with(r#"{"id":"1","type":"tokens-input"}"#, without, &env()).unwrap().as_deref(), Some("In: 7"));
        assert_eq!(render_with(r#"{"id":"1","type":"tokens-output","metadata":{"hide":"zero"}}"#, without, &env()).unwrap(), None);
        assert_eq!(render_with(r#"{"id":"1","type":"tokens-output"}"#, without, &env()).unwrap().as_deref(), Some("Out: 0"));
        assert_eq!(render_with(r#"{"id":"1","type":"tokens-cached"}"#, without, &env()).unwrap(), None);
        assert_eq!(render_with(r#"{"id":"1","type":"tokens-total"}"#, "{}", &env()).unwrap(), None);
        let missing = r#"{"transcript_path":"/nonexistent/t.jsonl"}"#;
        assert_eq!(render_with(r#"{"id":"1","type":"tokens-total"}"#, missing, &env()).unwrap().as_deref(), Some("Total: 0"));
    }
}
