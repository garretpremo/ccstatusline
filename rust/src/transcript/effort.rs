//! Effort changes a transcript records: the output of `/effort` and `/model`.

use super::record::EFFORT_MARKERS;
use crate::ansi::visible_text;
use crate::jstext::trim;

const MODEL_START: &str = "<local-command-stdout>Set model to";
const MODEL_END: &str = " effort</local-command-stdout>";

fn is_level_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-'
}

fn is_word_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// The level at the start of the text: the longest run of letters, digits and
/// dashes that ends at a word boundary.
fn leading_level(text: &str) -> Option<&str> {
    let run = &text[..text.find(|character| !is_level_character(character)).unwrap_or(text.len())];
    (1..=run.len()).rev().find_map(|end| {
        let before = char::from(run.as_bytes()[end - 1]);
        let after = text[end..].chars().next();
        (is_word_character(before) != after.is_some_and(is_word_character)).then_some(&run[..end])
    })
}

/// The level a `/model` result names: the text ends, in any case, with
/// ` with <level> effort</local-command-stdout>`.
fn model_level(text: &str) -> Option<&str> {
    let body_length =
        text.len().checked_sub(MODEL_END.len()).filter(|start| text.is_char_boundary(*start) && text[*start..].eq_ignore_ascii_case(MODEL_END))?;
    let body = &text[..body_length];
    let level_start = body.rfind(|character| !is_level_character(character)).map_or(0, |index| index + 1);
    let before = &body[..level_start];
    let with_start =
        before.len().checked_sub(" with ".len()).filter(|start| before.is_char_boundary(*start) && before[*start..].eq_ignore_ascii_case(" with "))?;
    (level_start < body.len() && with_start >= MODEL_START.len()).then_some(&body[level_start..])
}

/// What a message's text does to the effort level: `None` leaves it alone,
/// `Some(None)` clears it (a `/model` result that names none), and
/// `Some(Some(level))` sets it, to be normalized by the reader.
///
/// ```
/// use ccstatusline_rust::transcript::effort::update;
/// assert_eq!(update("<local-command-stdout>Set effort level to high (was low)"), Some(Some("high".to_string())));
/// assert_eq!(update("<local-command-stdout>Set model to Opus with max effort</local-command-stdout>"), Some(Some("max".to_string())));
/// assert_eq!(update("<local-command-stdout>Set model to Opus</local-command-stdout>"), Some(None));
/// assert_eq!(update("said: <local-command-stdout>Set effort level to high"), None);
/// ```
pub fn update(content: &str) -> Option<Option<String>> {
    let visible = visible_text(content);
    let visible = trim(&visible);
    if let Some(rest) = visible.strip_prefix(EFFORT_MARKERS[0]) {
        return leading_level(rest).map(|level| Some(level.to_string()));
    }
    visible.starts_with(EFFORT_MARKERS[1]).then(|| model_level(visible).map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effort_results_end_the_level_at_a_word_boundary() {
        let level = |rest: &str| update(&format!("<local-command-stdout>Set effort level to {rest}"));
        assert_eq!(level("HIGH"), Some(Some("HIGH".into())));
        assert_eq!(level("high-"), Some(Some("high".into())));
        assert_eq!(level("a-b_c"), Some(Some("a-".into())));
        assert_eq!(level("a-_c"), Some(Some("a-".into())));
        assert_eq!(level("-x"), Some(Some("-x".into())));
        assert_eq!(level("-"), None);
        assert_eq!(level("ab_"), None);
        assert_eq!(level(" high"), None);
        assert_eq!(update(" \x1b[1m<local-command-stdout>Set effort level to \x1b[0mlow\n"), Some(Some("low".into())));
    }

    #[test]
    fn model_results_name_a_level_only_at_their_end() {
        let model = |rest: &str| update(&format!("<local-command-stdout>Set model to {rest}"));
        assert_eq!(model("Opus 4 WITH Max EFFORT</LOCAL-COMMAND-STDOUT>"), Some(Some("Max".into())));
        assert_eq!(model("with x-1 effort</local-command-stdout>"), Some(Some("x-1".into())));
        assert_eq!(model("Opus with high effort</local-command-stdout> "), Some(Some("high".into())));
        assert_eq!(model("Opus with high effort</local-command-stdout>!"), Some(None));
        assert_eq!(model("Opus with  effort</local-command-stdout>"), Some(None));
        assert_eq!(model("Opus with hi gh effort</local-command-stdout>"), Some(None));
        assert_eq!(model("Opus with\thigh effort</local-command-stdout>"), Some(None));
        assert_eq!(update("<local-command-stdout>Set model towith high effort</local-command-stdout>"), None);
    }
}
