//! The `thinking-effort` widget.

use serde_json::Value;

use super::Context;
use crate::color::{ansi_code, check_spec, Level, Palette};
use crate::settings::Item;
use crate::status::Status;
use crate::unsupported::{unsupported, Fast};

const KNOWN_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// An effort level as the widget shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Effort {
    value: String,
    known: bool,
}

/// Lower-cases a level and accepts it when it is a known level or looks like
/// one: 2 to 20 characters of `a-z`, `0-9` and `-`, not all dashes.
fn normalize(value: &str) -> Option<Effort> {
    let value = value.to_lowercase();
    if KNOWN_LEVELS.contains(&value.as_str()) {
        return Some(Effort { value, known: true });
    }
    let plausible = (2..=20).contains(&value.len())
        && value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && value.bytes().any(|byte| byte != b'-');
    plausible.then_some(Effort { value, known: false })
}

/// What the payload says about effort.
enum FromStatus {
    /// A usable level.
    Level(Effort),
    /// An explicit `null`: the default level.
    Default,
    /// Nothing usable: the transcript and settings decide.
    Unknown,
}

fn from_status(status: &Status) -> FromStatus {
    match status.effort_level() {
        Some(Some(level)) => normalize(level).map_or(FromStatus::Unknown, FromStatus::Level),
        Some(None) => FromStatus::Default,
        None => FromStatus::Unknown,
    }
}

/// Whether the widget would look for an effort change in the transcript.
pub fn needs_transcript(status: &Status) -> bool {
    matches!(from_status(status), FromStatus::Unknown)
}

/// `effortLevel` from Claude Code's own settings file.
fn from_claude_settings(context: &Context<'_>) -> Fast<Option<Effort>> {
    let Ok(text) = std::fs::read_to_string(crate::claude::config_dir(context.env)?.join("settings.json")) else {
        return Ok(None);
    };
    let Ok(settings) = serde_json::from_str::<Value>(&text) else {
        return unsupported("Claude settings this port cannot judge");
    };
    Ok(settings.get("effortLevel").and_then(Value::as_str).and_then(normalize))
}

fn level_color(item: &Item, level: &str, palette: Palette) -> String {
    if let Some(custom) = item.meta(&format!("levelColor.{level}")).filter(|custom| !custom.is_empty()) {
        return custom.to_string();
    }
    match (level, palette) {
        ("low", _) => "brightBlack",
        ("medium", _) => "green",
        ("high", _) => "yellow",
        ("xhigh", Palette::Ansi16) => "brightMagenta",
        ("xhigh", _) => "ansi256:208",
        _ => "red",
    }
    .to_string()
}

/// Declines level colors this port does not render.
pub fn check(item: &Item) -> Fast<()> {
    item.metadata.iter().filter(|(key, value)| key.starts_with("levelColor.") && !value.is_empty()).try_for_each(|(_, value)| check_spec(value))
}

/// Renders the widget.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let effort = match from_status(context.status) {
        FromStatus::Level(effort) => Some(effort),
        FromStatus::Default => None,
        FromStatus::Unknown => match context.analysis()?.and_then(|analysis| analysis.effort.as_deref()).and_then(normalize) {
            Some(effort) => Some(effort),
            None => from_claude_settings(context)?,
        },
    };
    let (text, level) = match &effort {
        None => ("default".to_string(), None),
        Some(effort) if effort.known => (effort.value.clone(), Some(effort.value.as_str())),
        Some(effort) => (format!("{}?", effort.value), None),
    };
    let label = if item.raw_value { "" } else { item.meta("label").unwrap_or("Thinking: ") };
    let (open, close) = match item.meta("brackets") {
        Some(brackets @ ("()" | "[]" | "{}" | "<>")) => brackets.split_at(1),
        _ => ("", ""),
    };
    let color_level: Level = context.settings.level;
    if !item.flag("levelColors") || color_level.0 == 0 {
        return Ok(Some(format!("{open}{label}{text}{close}")));
    }

    let value_color = level.map(|level| level_color(item, level, color_level.palette()));
    let bracket_color = if item.meta("bracketColor") == Some("widget") { None } else { value_color.clone() };
    let paint = |text: &str, color: &Option<String>| -> String {
        let code = color.as_deref().map(|color| ansi_code(color, color_level, false)).unwrap_or_default();
        if text.is_empty() || code.is_empty() {
            text.to_string()
        } else {
            format!("{code}{text}\x1b[39m")
        }
    };
    Ok(Some(format!("{}{label}{}{}", paint(open, &bracket_color), paint(&text, &value_color), paint(close, &bracket_color))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{env, render_with, transcript_file};

    fn render(extra: &str, payload: &str) -> Fast<Option<String>> {
        render_with(&format!(r#"{{"id":"1","type":"thinking-effort"{extra}}}"#), payload, &env())
    }

    #[test]
    fn levels_from_the_payload() {
        assert_eq!(render("", r#"{"effort":{"level":"HIGH"}}"#).unwrap().unwrap(), "Thinking: high");
        assert_eq!(render(r#","rawValue":true"#, r#"{"effort":{"level":"xhigh"}}"#).unwrap().unwrap(), "xhigh");
        assert_eq!(render("", r#"{"effort":{"level":"super-max"}}"#).unwrap().unwrap(), "Thinking: super-max?");
        assert_eq!(render("", r#"{"effort":{"level":null}}"#).unwrap().unwrap(), "Thinking: default");
        assert_eq!(render(r#","metadata":{"brackets":"[]","label":"T:"}"#, r#"{"effort":{"level":"low"}}"#).unwrap().unwrap(), "[T:low]");
        assert_eq!(render(r#","metadata":{"brackets":"<<"}"#, r#"{"effort":{"level":"low"}}"#).unwrap().unwrap(), "Thinking: low");
        assert_eq!(normalize("--"), None);
        assert_eq!(normalize("x"), None);
        assert_eq!(normalize("has space"), None);
    }

    #[test]
    fn level_colors_paint_only_the_level() {
        let colored = r#","metadata":{"levelColors":"true","brackets":"()"}"#;
        assert_eq!(
            render(colored, r#"{"effort":{"level":"high"}}"#).unwrap().unwrap(),
            "\x1b[38;5;178m(\x1b[39mThinking: \x1b[38;5;178mhigh\x1b[39m\x1b[38;5;178m)\x1b[39m"
        );
        assert_eq!(render(colored, r#"{"effort":{"level":"odd-one"}}"#).unwrap().unwrap(), "(Thinking: odd-one?)");
        let widget_brackets = r#","metadata":{"levelColors":"true","brackets":"()","bracketColor":"widget","levelColor.max":"hex:ff0000"}"#;
        assert_eq!(render(widget_brackets, r#"{"effort":{"level":"max"}}"#).unwrap().unwrap(), "(Thinking: \x1b[38;5;196mmax\x1b[39m)");
        assert!(render(r#","metadata":{"levelColor.low":"gradient:x"}"#, "{}").is_err());
        for (level, code) in [("low", "59"), ("medium", "70"), ("xhigh", "208"), ("max", "160")] {
            let payload = format!(r#"{{"effort":{{"level":"{level}"}}}}"#);
            assert!(render(r#","rawValue":true,"metadata":{"levelColors":"true"}"#, &payload).unwrap().unwrap().starts_with(&format!("\x1b[38;5;{code}m")));
        }
        assert_eq!(level_color(&Item::default(), "xhigh", Palette::Ansi16), "brightMagenta");
    }

    #[test]
    fn falls_back_to_the_transcript_and_claude_settings() {
        assert_eq!(render("", "{}").unwrap().unwrap(), "Thinking: default");
        assert_eq!(render("", r#"{"effort":{"level":""}}"#).unwrap().unwrap(), "Thinking: default");
        let changed =
            transcript_file("effort", &[r#"{"type":"user","message":{"content":"<local-command-stdout>Set effort level to high</local-command-stdout>"}}"#]);
        assert_eq!(render("", &format!(r#"{{"transcript_path":"{changed}"}}"#)).unwrap().unwrap(), "Thinking: high");
        assert_eq!(render("", &format!(r#"{{"transcript_path":"{changed}","effort":{{"level":"low"}}}}"#)).unwrap().unwrap(), "Thinking: low");
        std::fs::remove_file(&changed).unwrap();

        let home = std::env::temp_dir().join(format!("ccsl-rs-effort-home-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), r#"{"effortLevel":"Medium"}"#).unwrap();
        let mut env = env();
        env.home = home.clone();
        let item = r#"{"id":"1","type":"thinking-effort"}"#;
        assert_eq!(render_with(item, "{}", &env).unwrap().unwrap(), "Thinking: medium");
        std::fs::write(home.join(".claude/settings.json"), r#"{"effortLevel":5}"#).unwrap();
        assert_eq!(render_with(item, "{}", &env).unwrap().unwrap(), "Thinking: default");
        std::fs::write(home.join(".claude/settings.json"), "broken").unwrap();
        assert!(render_with(item, "{}", &env).is_err());

        let custom = home.join("custom");
        std::fs::create_dir_all(&custom).unwrap();
        std::fs::write(custom.join("settings.json"), r#"{"effortLevel":"max"}"#).unwrap();
        env.vars.insert("CLAUDE_CONFIG_DIR".into(), custom.to_str().unwrap().into());
        assert_eq!(render_with(item, "{}", &env).unwrap().unwrap(), "Thinking: max");
        env.vars.insert("CLAUDE_CONFIG_DIR".into(), custom.join("settings.json").to_str().unwrap().into());
        assert!(render_with(item, "{}", &env).is_err(), "falls back to the default directory, whose settings are broken");
        env.vars.insert("CLAUDE_CONFIG_DIR".into(), "relative/dir".into());
        assert!(render_with(item, "{}", &env).is_err());
        std::fs::remove_dir_all(home).unwrap();
    }
}
