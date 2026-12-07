//! Widgets that print one field of the status payload.

use super::{labeled, Context};
use crate::jstext::trim_end;
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};

/// Removes a trailing parenthetical, as in `Opus 4 (1M context)`: when the
/// name ends in `)`, everything from the first `(` of its last line, and the
/// whitespace before it.
fn without_trailing_parenthetical(name: &str) -> &str {
    if !name.ends_with(')') {
        return name;
    }
    let last_line = name
        .char_indices()
        .rev()
        .find(|(_, character)| matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        .map_or(0, |(index, character)| index + character.len_utf8());
    match name[last_line..].find('(') {
        Some(open) => trim_end(&name[..last_line + open]),
        None => name,
    }
}

/// The `model` widget: the model's display name.
pub fn model(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let name = context.status.model_name().filter(|name| !name.is_empty());
    Ok(name.map(|name| labeled(item, "Model: ", without_trailing_parenthetical(name))))
}

/// The `claude-session-id` widget.
pub fn session_id(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let id = context.status.session_id().filter(|id| !id.is_empty());
    Ok(id.map(|id| labeled(item, "Session ID: ", id)))
}

/// A widget's `format` option: one of its formats, else its default.
fn format<'a>(item: &'a Item, formats: &[&'a str], default: &'a str) -> &'a str {
    item.meta("format").filter(|format| formats.contains(format)).unwrap_or(default)
}

/// The `output-style` widget.
pub fn output_style(item: &Item, context: &Context<'_>) -> Option<String> {
    let name = context.status.section_text("output_style", "name").filter(|name| !name.is_empty())?;
    (name != "default" || !item.hides("default-value")).then(|| labeled(item, "Style: ", name))
}

/// The `version` widget: Claude Code's version.
pub fn version(item: &Item, context: &Context<'_>) -> Option<String> {
    let version = context.status.raw_text("version").filter(|version| !version.is_empty())?;
    Some(if item.raw_value { version.to_string() } else { format!("v{version}") })
}

/// The `vim-mode` widget.
pub fn vim_mode(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let Some(mode) = context.status.section_text("vim", "mode") else {
        return Ok(None);
    };
    let format = format(item, &["icon-dash-letter", "icon-letter", "icon", "letter", "word"], "icon-dash-letter");
    let icon = if item.flag("nerdFont") && format.starts_with("icon") { "\u{e62b}" } else { "v" };
    let letter = match (mode, mode.chars().next()) {
        ("NORMAL", _) => "N",
        ("INSERT", _) => "I",
        // The original takes one UTF-16 unit, which is half of such a character.
        (_, Some(first)) if first.len_utf16() == 2 => return unsupported("vim mode starting outside the Basic Multilingual Plane"),
        (_, Some(first)) => &mode[..first.len_utf8()],
        (_, None) => mode,
    };
    Ok(Some(match format {
        "icon-letter" => format!("{icon} {letter}"),
        "icon" => icon.to_string(),
        "letter" => letter.to_string(),
        "word" => mode.to_string(),
        _ => format!("{icon}-{letter}"),
    }))
}

/// The `fast-mode` widget.
pub fn fast_mode(item: &Item, context: &Context<'_>) -> Option<String> {
    let enabled = context.status.fast_mode()?;
    if !enabled && item.hides("off") {
        return None;
    }
    let format = format(item, &["icon-text", "icon", "text", "word"], "icon-text");
    let uses_nerd_font = item.flag("nerdFont") && (format == "icon" || (format == "icon-text" && !item.raw_value));
    let (state, dot) = if enabled { ("on", "\u{25c9}") } else { ("off", "\u{25cb}") };
    let icon = match (uses_nerd_font, enabled) {
        (false, _) => "\u{26a1}",
        (true, true) => "\u{f0241}",
        (true, false) => "\u{f0243}",
    };
    Some(match (format, item.raw_value) {
        ("icon", _) if uses_nerd_font => icon.to_string(),
        ("icon", true) => dot.to_string(),
        ("icon", false) => format!("{icon} {dot}"),
        ("word", false) => format!("fast {state}"),
        ("icon-text", false) => format!("{icon} {state}"),
        _ => state.to_string(),
    })
}

/// The `worktree-mode` widget: a mark while the session runs in a worktree.
pub fn worktree_mode(item: &Item, context: &Context<'_>) -> Option<String> {
    let is_in_worktree = context.status.section("worktree").is_some();
    if item.raw_value {
        return Some(is_in_worktree.to_string());
    }
    let symbol = item.character.as_deref().unwrap_or("\u{2387}");
    (is_in_worktree && !symbol.is_empty()).then(|| symbol.to_string())
}

/// The `worktree-name`, `worktree-branch` and `worktree-original-branch` widgets.
pub fn worktree_field(item: &Item, context: &Context<'_>) -> Option<String> {
    let field = match item.kind.as_str() {
        "worktree-name" => "name",
        "worktree-branch" => "branch",
        _ => "original_branch",
    };
    context.status.section_text("worktree", field).map(str::to_string)
}

/// The `terminal-width` widget.
pub fn terminal_width(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    match context.terminal_width {
        Some(width) => Ok((width > 0).then(|| labeled(item, "Term: ", &width.to_string()))),
        // The original then probes for a terminal a second time, in its own way.
        None => unsupported("terminal width from a second probe"),
    }
}

#[cfg(test)]
mod tests {
    use super::without_trailing_parenthetical;
    use crate::widgets::testing::{env, render_with};

    #[test]
    fn model_name_drops_its_parenthetical() {
        assert_eq!(without_trailing_parenthetical("Opus 4.1 (1M context)"), "Opus 4.1");
        assert_eq!(without_trailing_parenthetical("A (b) c (d)"), "A");
        assert_eq!(without_trailing_parenthetical("A (b) c"), "A (b) c");
        assert_eq!(without_trailing_parenthetical("odd)"), "odd)");
        assert_eq!(without_trailing_parenthetical("A (b\nc (d)"), "A (b\nc");
        assert_eq!(without_trailing_parenthetical("A (b\n (d)"), "A (b");
        assert_eq!(without_trailing_parenthetical("A\u{a0}\u{feff}(b)"), "A");
        let rendered = render_with(r#"{"id":"1","type":"model"}"#, r#"{"model":{"display_name":"Fable 5.2 (beta)"}}"#, &env());
        assert_eq!(rendered.unwrap().as_deref(), Some("Model: Fable 5.2"));
        let raw = render_with(r#"{"id":"1","type":"model","rawValue":true}"#, r#"{"model":"opus"}"#, &env());
        assert_eq!(raw.unwrap().as_deref(), Some("opus"));
        assert_eq!(render_with(r#"{"id":"1","type":"model"}"#, r#"{"model":{"display_name":""}}"#, &env()).unwrap(), None);
        assert_eq!(render_with(r#"{"id":"1","type":"model"}"#, "{}", &env()).unwrap(), None);
    }

    #[test]
    fn session_id_is_labeled() {
        let rendered = render_with(r#"{"id":"1","type":"claude-session-id"}"#, r#"{"session_id":"abc-1"}"#, &env());
        assert_eq!(rendered.unwrap().as_deref(), Some("Session ID: abc-1"));
        assert_eq!(render_with(r#"{"id":"1","type":"claude-session-id"}"#, r#"{"session_id":""}"#, &env()).unwrap(), None);
    }
}
