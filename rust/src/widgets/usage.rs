//! The usage widgets: `session-usage`, `weekly-usage`, `reset-timer` and
//! `session-clock`.

use super::context_bar::bar_with_cursor;
use super::{labeled, Context};
use crate::blocks::BLOCK_MS;
use crate::jsnum::to_fixed;
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};
use crate::usage::is_at_session_limit;

const FIVE_HOURS_MS: f64 = 5.0 * 60.0 * 60.0 * 1000.0;
const SEVEN_DAYS_MS: f64 = 7.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// How far through a usage window the current time is.
struct Window {
    remaining_ms: f64,
    elapsed_percent: f64,
}

fn window(reset_ms: i64, now_ms: i64, duration_ms: f64) -> Window {
    let elapsed_ms = (now_ms as f64 - (reset_ms as f64 - duration_ms)).clamp(0.0, duration_ms);
    Window { remaining_ms: duration_ms - elapsed_ms, elapsed_percent: elapsed_ms / duration_ms * 100.0 }
}

/// The bar a `display` mode draws for a percent, with the figure where the
/// mode shows one; `None` for the plain (text) mode.
fn usage_bar(item: &Item, percent: f64, cursor: Option<f64>) -> Option<String> {
    let figure = format!("{}%", to_fixed(percent, 1));
    Some(match item.meta("display")? {
        "progress" => format!("[{}] {figure}", bar_with_cursor(percent, 32, '\u{2588}', '\u{2591}', cursor)),
        "progress-short" => format!("[{}] {figure}", bar_with_cursor(percent, 16, '\u{2588}', '\u{2591}', cursor)),
        "line" => format!("{} {figure}", bar_with_cursor(percent, 16, '\u{2501}', '\u{2500}', cursor)),
        "slider" => format!("{} {figure}", bar_with_cursor(percent, 10, '\u{2593}', '\u{2591}', cursor)),
        "slider-only" => bar_with_cursor(percent, 10, '\u{2593}', '\u{2591}', cursor),
        _ => return None,
    })
}

/// The `session-usage` and `weekly-usage` widgets.
pub fn percent(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let usage = context.usage()?;
    let is_session = item.kind == "session-usage";
    if is_session && item.hides("at-limit") && is_at_session_limit(usage, context.status) {
        return Ok(None);
    }
    let (used, reset_ms, duration_ms, label) = match (is_session, usage) {
        (true, Some(usage)) => (usage.session, usage.session_reset_ms, FIVE_HOURS_MS, "5h: "),
        (false, Some(usage)) => (usage.weekly, usage.weekly_reset_ms, SEVEN_DAYS_MS, "Weekly: "),
        (_, None) => return Ok(None),
    };
    let Some(used) = used else {
        // A failed fetch shows in place of the figure it left missing.
        return Ok(usage.and_then(|usage| usage.error).filter(|_| !item.hides("no-data")).map(|error| error.message().to_string()));
    };
    let inverted = item.flag("invert");
    let clamped = used.clamp(0.0, 100.0);
    let shown = if inverted { 100.0 - clamped } else { clamped };
    let cursor = match (item.flag("cursor") && item.meta("display").is_some(), reset_ms) {
        (false, _) => None,
        (true, Some(reset_ms)) => {
            let window = window(reset_ms, context.env.now_ms, duration_ms);
            Some(if inverted { 100.0 - window.elapsed_percent } else { window.elapsed_percent })
        }
        // Without a reset time the session's window is the 5-hour block its transcripts show.
        (true, None) if is_session => context.block_start()?.map(|start| {
            let window = window(start + BLOCK_MS, context.env.now_ms, duration_ms);
            if inverted {
                100.0 - window.elapsed_percent
            } else {
                window.elapsed_percent
            }
        }),
        (true, None) => None,
    };
    let value = usage_bar(item, shown, cursor).unwrap_or_else(|| format!("{}%", to_fixed(shown, 1)));
    Ok(Some(labeled(item, label, &value)))
}

/// `1d 3hr 5m` (or `1d3h5m` when compact) for a duration.
fn format_duration(duration_ms: f64, compact: bool) -> String {
    let clamped = duration_ms.max(0.0);
    let total_hours = (clamped / 3_600_000.0).floor();
    let minutes = ((clamped % 3_600_000.0) / 60_000.0).floor();
    let (days, hours) = ((total_hours / 24.0).floor(), total_hours % 24.0);
    let mut parts = Vec::new();
    if days > 0.0 {
        parts.push(format!("{days}d"));
    }
    if hours > 0.0 {
        parts.push(format!("{hours}{}", if compact { "h" } else { "hr" }));
    }
    if minutes > 0.0 {
        parts.push(format!("{minutes}m"));
    }
    if parts.is_empty() {
        "0m".to_string()
    } else {
        parts.join(if compact { "" } else { " " })
    }
}

/// The `reset-timer` widget: time left in the 5-hour window.
pub fn reset_timer(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let usage = context.usage()?;
    if !is_at_session_limit(usage, context.status) && item.hides("under-limit") {
        return Ok(None);
    }
    let reported = usage.and_then(|usage| usage.session_reset_ms);
    // Without a reset time the window is the 5-hour block the transcripts show.
    let Some(reset_ms) = reported.map_or_else(|| context.block_start().map(|start| start.map(|start| start + BLOCK_MS)), |reset| Ok(Some(reset)))? else {
        if item.hides("no-data") {
            return Ok(None);
        }
        if let Some(error) = usage.and_then(|usage| usage.error) {
            return Ok(Some(error.message().to_string()));
        }
        let label = if usage_bar(item, 0.0, None).is_some() { "Reset " } else { "Reset: " };
        return Ok(Some(labeled(item, label, "[Loading]")));
    };
    let window = window(reset_ms, context.env.now_ms, FIVE_HOURS_MS);
    let percent = if item.flag("invert") { 100.0 - window.elapsed_percent } else { window.elapsed_percent };
    if let Some(bar) = usage_bar(item, percent, None) {
        return Ok(Some(labeled(item, "Reset ", &bar)));
    }
    if item.flag("absolute") {
        return unsupported("reset time as a date");
    }
    Ok(Some(labeled(item, "Reset: ", &format_duration(window.remaining_ms, item.flag("compact")))))
}

/// The `session-clock` widget: how long the session has run.
pub fn session_clock(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let hide_zero = item.hides("zero");
    let reported = context.status.section_number("cost", "total_duration_ms").filter(|duration| duration.is_finite() && *duration >= 0.0);
    let duration = match reported {
        Some(duration_ms) if duration_ms < 60_000.0 && hide_zero => return Ok(None),
        Some(duration_ms) => {
            let total_minutes = (duration_ms / 60_000.0).floor();
            let (hours, minutes) = ((total_minutes / 60.0).floor(), total_minutes % 60.0);
            match (total_minutes < 1.0, hours == 0.0, minutes == 0.0) {
                (true, _, _) => "<1m".to_string(),
                (_, true, _) => format!("{minutes}m"),
                (_, _, true) => format!("{hours}hr"),
                _ => format!("{hours}hr {minutes}m"),
            }
        }
        None => context.analysis()?.and_then(|analysis| analysis.session_duration.clone()).unwrap_or_else(|| "0m".to_string()),
    };
    if reported.is_none() && hide_zero && (duration == "0m" || duration == "<1m") {
        return Ok(None);
    }
    Ok(Some(labeled(item, "Session: ", &duration)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{env, render_with};

    #[test]
    fn durations() {
        assert_eq!(format_duration(0.0, false), "0m");
        assert_eq!(format_duration(-5.0, false), "0m");
        assert_eq!(format_duration(59_999.0, false), "0m");
        assert_eq!(format_duration(16_200_000.0, false), "4hr 30m");
        assert_eq!(format_duration(16_200_000.0, true), "4h30m");
        assert_eq!(format_duration(97_500_000.0, false), "1d 3hr 5m");
        assert_eq!(format_duration(86_400_000.0, true), "1d");
    }

    #[test]
    fn session_clock_reads_the_payload_first() {
        let render = |extra: &str, payload: &str| render_with(&format!(r#"{{"id":"1","type":"session-clock"{extra}}}"#), payload, &env()).unwrap();
        assert_eq!(render("", r#"{"cost":{"total_duration_ms":8100000}}"#).as_deref(), Some("Session: 2hr 15m"));
        assert_eq!(render(r#","rawValue":true"#, r#"{"cost":{"total_duration_ms":7200000}}"#).as_deref(), Some("2hr"));
        assert_eq!(render("", r#"{"cost":{"total_duration_ms":660000}}"#).as_deref(), Some("Session: 11m"));
        assert_eq!(render("", r#"{"cost":{"total_duration_ms":59999}}"#).as_deref(), Some("Session: <1m"));
        assert_eq!(render(r#","metadata":{"hide":"zero"}"#, r#"{"cost":{"total_duration_ms":59999}}"#), None);
        assert_eq!(render("", "{}").as_deref(), Some("Session: 0m"));
        assert_eq!(render(r#","metadata":{"hide":"zero"}"#, "{}"), None);
    }

    #[test]
    fn percent_widgets_from_the_payload() {
        let reset = (env().now_ms + 9_000_000) / 1000;
        let payload = format!(r#"{{"rate_limits":{{"five_hour":{{"used_percentage":25,"resets_at":{reset}}},"seven_day":{{"used_percentage":101}}}}}}"#);
        let render = |kind: &str, extra: &str| render_with(&format!(r#"{{"id":"1","type":"{kind}"{extra}}}"#), &payload, &env());
        assert_eq!(render("session-usage", "").unwrap().unwrap(), "5h: 25.0%");
        assert_eq!(render("session-usage", r#","metadata":{"invert":"true"}"#).unwrap().unwrap(), "5h: 75.0%");
        assert_eq!(render("weekly-usage", r#","rawValue":true"#).unwrap().unwrap(), "100.0%");
        assert_eq!(
            render("session-usage", r#","rawValue":true,"metadata":{"display":"slider-only"}"#).unwrap().unwrap(),
            "\u{2593}\u{2593}\u{2593}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}"
        );
        assert!(render("session-usage", r#","metadata":{"display":"progress"}"#).unwrap().unwrap().ends_with("] 25.0%"));
        assert!(render("session-usage", r#","metadata":{"display":"line","cursor":"true"}"#).unwrap().unwrap().contains('\u{2502}'));
        // The weekly reset is missing and cannot be fetched without a login: no cursor.
        assert!(render("weekly-usage", r#","metadata":{"display":"slider","cursor":"true"}"#).unwrap().unwrap().ends_with("\u{2593} 100.0%"));
        assert_eq!(render("session-usage", r#","metadata":{"display":"bogus","cursor":"true"}"#).unwrap().unwrap(), "5h: 25.0%");
        assert_eq!(render("reset-timer", "").unwrap().unwrap(), "Reset: 2hr 30m");
        assert_eq!(render("reset-timer", r#","metadata":{"compact":"true"}"#).unwrap().unwrap(), "Reset: 2h30m");
        assert_eq!(
            render("reset-timer", r#","metadata":{"display":"progress-short"}"#).unwrap().unwrap(),
            "Reset [\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2588}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591}] 50.0%"
        );
        assert_eq!(
            render("reset-timer", r#","metadata":{"display":"slider","invert":"true"}"#).unwrap().unwrap(),
            "Reset \u{2593}\u{2593}\u{2593}\u{2593}\u{2593}\u{2591}\u{2591}\u{2591}\u{2591}\u{2591} 50.0%"
        );
        assert!(render("reset-timer", r#","metadata":{"absolute":"true"}"#).is_err());
        assert_eq!(render("reset-timer", r#","metadata":{"hide":"under-limit"}"#).unwrap(), None);
    }

    #[test]
    fn missing_usage_shows_why_or_nothing() {
        let render = |kind: &str, extra: &str, payload: &str| render_with(&format!(r#"{{"id":"1","type":"{kind}"{extra}}}"#), payload, &env());
        // The test home holds no login, so nothing can be fetched.
        assert_eq!(render("session-usage", "", "{}").unwrap().unwrap(), "[No credentials]");
        assert_eq!(render("session-usage", r#","metadata":{"hide":"no-data"}"#, "{}").unwrap(), None);
        let partial = r#"{"rate_limits":{"five_hour":{"used_percentage":100}}}"#;
        assert_eq!(render("reset-timer", "", partial).unwrap().unwrap(), "Reset: [Loading]");
        assert_eq!(render("reset-timer", r#","metadata":{"hide":"no-data"}"#, partial).unwrap(), None);
        let at_limit = r#"{"rate_limits":{"five_hour":{"used_percentage":100,"resets_at":1}}}"#;
        assert_eq!(render("session-usage", r#","metadata":{"hide":"at-limit"}"#, at_limit).unwrap(), None);
    }
}
