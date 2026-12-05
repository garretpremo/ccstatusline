//! Widgets that print one field of the status payload.

use super::{labeled, Context};
use crate::jstext::trim_end;
use crate::settings::Item;
use crate::unsupported::Fast;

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
