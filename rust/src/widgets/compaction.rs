//! The `compaction-counter` widget: how often the context was compacted.

use super::tokens::format_tokens;
use super::Context;
use crate::settings::Item;
use crate::unsupported::Fast;

const ICON: char = '\u{21bb}';
const NERD_FONT_ICON: char = '\u{f021}';

fn format(item: &Item) -> &str {
    match item.meta("format") {
        Some(format @ ("text-and-number" | "number")) => format,
        _ => "icon-space-number",
    }
}

/// The glyph before the count. Only the icon format draws one, so only there
/// does `metadata.nerdFont` swap it.
fn icon(item: &Item) -> char {
    if item.flag("nerdFont") && format(item) == "icon-space-number" {
        NERD_FONT_ICON
    } else {
        ICON
    }
}

/// Renders the widget.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let stats = context.analysis()?.map(|analysis| analysis.compaction).unwrap_or_default();
    let hide_zero = item.hides("zero");
    let single = match item.meta("metric") {
        Some("auto") => Some(stats.auto as f64),
        Some("manual") => Some(stats.manual as f64),
        Some("unknown") => Some(stats.unknown as f64),
        Some("reclaimed") => Some(stats.tokens_reclaimed),
        _ => None,
    };
    if let Some(value) = single {
        if value == 0.0 && hide_zero {
            return Ok(None);
        }
        return Ok(Some(if item.meta("metric") == Some("reclaimed") { format_tokens(value, 1)? } else { format!("{value}") }));
    }
    if stats.count == 0 && hide_zero {
        return Ok(None);
    }

    let mut output = match format(item) {
        "text-and-number" => format!("Compactions: {}", stats.count),
        "number" => stats.count.to_string(),
        _ => format!("{} {}", icon(item), stats.count),
    };
    if item.flag("showTriggers") {
        let parts: Vec<String> = [(stats.auto, "auto"), (stats.manual, "manual"), (stats.unknown, "unknown")]
            .iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, name)| format!("{count} {name}"))
            .collect();
        if !parts.is_empty() {
            output.push_str(&format!(" ({})", parts.join(", ")));
        }
    }
    if item.flag("showReclaimed") && stats.tokens_reclaimed > 0.0 {
        output.push_str(&format!(" {}{}", item.meta("symbolReclaimed").unwrap_or("\u{2193}"), format_tokens(stats.tokens_reclaimed, 1)?));
    }
    Ok(Some(output))
}

#[cfg(test)]
mod tests {
    use crate::widgets::testing::{env, render_with, transcript_file};

    #[test]
    fn counts_and_options() {
        let path = transcript_file(
            "compaction",
            &[
                r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":180000,"postTokens":30000}}"#,
                r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"manual","preTokens":100000,"postTokens":20000}}"#,
                r#"{"type":"system","subtype":"compact_boundary"}"#,
                r#"{"type":"system","subtype":"compact_boundary","isSidechain":true}"#,
            ],
        );
        let payload = format!(r#"{{"transcript_path":"{path}"}}"#);
        let render = |extra: &str| render_with(&format!(r#"{{"id":"1","type":"compaction-counter"{extra}}}"#), &payload, &env());
        assert_eq!(render("").unwrap().unwrap(), "\u{21bb} 3");
        assert_eq!(
            render(r#","metadata":{"format":"text-and-number","showTriggers":"true","showReclaimed":"true"}"#).unwrap().unwrap(),
            "Compactions: 3 (1 auto, 1 manual, 1 unknown) \u{2193}230.0k"
        );
        assert_eq!(render(r#","metadata":{"format":"number","showReclaimed":"true","symbolReclaimed":""}"#).unwrap().unwrap(), "3 230.0k");
        assert_eq!(render(r#","metadata":{"metric":"auto"}"#).unwrap().unwrap(), "1");
        assert_eq!(render(r#","metadata":{"metric":"reclaimed"}"#).unwrap().unwrap(), "230.0k");
        assert_eq!(render(r#","metadata":{"nerdFont":"true"}"#).unwrap().unwrap(), "\u{f021} 3");
        assert_eq!(render(r#","metadata":{"nerdFont":"true","format":"number"}"#).unwrap().unwrap(), "3");
        assert_eq!(render(r#","metadata":{"nerdFont":"true","format":"text-and-number"}"#).unwrap().unwrap(), "Compactions: 3");
        assert_eq!(render(r#","metadata":{"nerdFont":"false"}"#).unwrap().unwrap(), "\u{21bb} 3");
        std::fs::remove_file(&path).unwrap();

        let none = |extra: &str| render_with(&format!(r#"{{"id":"1","type":"compaction-counter"{extra}}}"#), "{}", &env()).unwrap();
        assert_eq!(none("").unwrap(), "\u{21bb} 0");
        assert_eq!(none(r#","metadata":{"hide":"zero"}"#), None);
        assert_eq!(none(r#","metadata":{"hide":"zero","metric":"manual"}"#), None);
        assert_eq!(none(r#","metadata":{"metric":"unknown","showTriggers":"true"}"#).unwrap(), "0");
    }
}
