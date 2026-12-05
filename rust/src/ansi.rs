//! Measuring and cutting text that carries color codes and hyperlinks.
//!
//! The Node original measures any Unicode text with the `string-width`
//! package. This port only vouches for text it can measure identically:
//! printable ASCII plus the handful of one-column glyphs its own widgets draw.
//! [`guard`] turns anything else into an [`Unsupported`], which sends the
//! render to the original.

use crate::unsupported::{unsupported, Fast};

const ESC: char = '\x1b';
const BEL: char = '\x07';

/// One-column glyphs the ported widgets draw themselves.
const NARROW_GLYPHS: &[char] = &['\u{2387}', '\u{2591}', '\u{2593}', '\u{2588}', '\u{2191}', '\u{2193}', '\u{21bb}', '\u{2500}', '\u{2501}', '\u{2502}'];

/// Whether this port measures the character exactly as the original does.
pub fn is_measurable(character: char) -> bool {
    matches!(character, ' '..='~') || NARROW_GLYPHS.contains(&character)
}

/// Accepts text that arrives from outside (the payload, settings, git) only
/// when every character is measurable and none is a control character.
///
/// ```
/// use ccstatusline_rust::ansi::guard;
/// assert!(guard("feature/login", "branch").is_ok());
/// assert!(guard("caf\u{e9}", "branch").is_err());
/// assert!(guard("a\x1b[31m", "branch").is_err());
/// ```
pub fn guard(text: &str, what: &str) -> Fast<()> {
    match text.chars().find(|character| !is_measurable(*character)) {
        Some(character) => unsupported(format!("{what} holds U+{:04X}", character as u32)),
        None => Ok(()),
    }
}

/// An escape sequence found in a line.
struct Escape<'a> {
    sequence: &'a str,
    /// Set for an OSC 8 hyperlink: `true` opens a link, `false` closes one.
    link: Option<bool>,
}

/// Parses the escape sequence starting at byte `index`, if one starts there.
/// Only the two kinds this port emits are expected: SGR (`ESC [ ... m`) and
/// OSC 8 hyperlinks ended by `ESC \\`.
fn parse_escape(text: &str, index: usize) -> Option<Escape<'_>> {
    let rest = &text[index..];
    let mut characters = rest.char_indices();
    if characters.next()?.1 != ESC {
        return None;
    }
    match characters.next() {
        Some((_, '[')) => {
            let end = rest[2..]
                .char_indices()
                .find(|(_, character)| ('\x40'..='\x7e').contains(character))
                .map_or(rest.len(), |(offset, character)| 2 + offset + character.len_utf8());
            Some(Escape { sequence: &rest[..end], link: None })
        }
        Some((_, ']')) => {
            let body = &rest[2..];
            let (body_end, end) = match body.find([BEL, ESC]) {
                Some(position) if body[position..].starts_with(BEL) => (position, 2 + position + 1),
                Some(position) if body[position..].starts_with("\x1b\\") => (position, 2 + position + 2),
                _ => return Some(Escape { sequence: rest, link: None }),
            };
            Some(Escape { sequence: &rest[..end], link: link_action(&body[..body_end]) })
        }
        Some((offset, character)) => Some(Escape { sequence: &rest[..offset + character.len_utf8()], link: None }),
        None => Some(Escape { sequence: rest, link: None }),
    }
}

/// Whether an OSC body opens (`Some(true)`) or closes (`Some(false)`) a hyperlink.
fn link_action(body: &str) -> Option<bool> {
    let parameters = body.strip_prefix("8;")?;
    let url = &parameters[parameters.find(';')? + 1..];
    Some(!url.is_empty())
}

/// The text with every escape sequence removed.
///
/// ```
/// use ccstatusline_rust::ansi::visible_text;
/// assert_eq!(visible_text("\x1b[31mred\x1b[39m"), "red");
/// assert_eq!(visible_text("\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\"), "link");
/// ```
pub fn visible_text(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if let Some(escape) = parse_escape(text, index) {
            index += escape.sequence.len();
            continue;
        }
        let run_end = text[index..].find(ESC).map_or(text.len(), |offset| index + offset);
        result.push_str(&text[index..run_end]);
        index = run_end;
    }
    result
}

/// Columns the text takes on screen, escape sequences excluded.
///
/// ```
/// use ccstatusline_rust::ansi::visible_width;
/// assert_eq!(visible_width("\x1b[1mab\x1b[22m c").unwrap(), 4);
/// ```
pub fn visible_width(text: &str) -> Fast<usize> {
    let visible = visible_text(text);
    guard(&visible, "rendered text")?;
    Ok(visible.chars().count())
}

/// Cuts a styled line to `max_width` columns, ending it with `...` when
/// `ellipsis` is set and closing a hyperlink left open by the cut.
///
/// ```
/// use ccstatusline_rust::ansi::truncate;
/// assert_eq!(truncate("\x1b[31mabcdef\x1b[39m", 5, true).unwrap(), "\x1b[31mab...");
/// assert_eq!(truncate("abc", 5, true).unwrap(), "abc");
/// assert_eq!(truncate("abcdef", 2, true).unwrap(), "..");
/// ```
pub fn truncate(text: &str, max_width: usize, ellipsis: bool) -> Fast<String> {
    if max_width == 0 {
        return Ok(String::new());
    }
    if visible_width(text)? <= max_width {
        return Ok(text.to_string());
    }
    let ellipsis_width = if ellipsis { 3 } else { 0 };
    if ellipsis && max_width <= ellipsis_width {
        return Ok(".".repeat(max_width));
    }

    let target = max_width - ellipsis_width;
    let mut output = String::with_capacity(text.len());
    let mut width = 0;
    let mut index = 0;
    let mut link_open = false;
    while index < text.len() {
        if let Some(escape) = parse_escape(text, index) {
            output.push_str(escape.sequence);
            index += escape.sequence.len();
            link_open = escape.link.unwrap_or(link_open);
            continue;
        }
        if width + 1 > target {
            break;
        }
        let character = text[index..].chars().next().unwrap_or(' ');
        output.push(character);
        index += character.len_utf8();
        width += 1;
    }
    if link_open {
        output.push_str("\x1b]8;;\x1b\\");
    }
    if ellipsis {
        output.push_str("...");
    }
    Ok(output)
}

/// The text without its color and attribute codes (`ESC [ ... m`).
///
/// ```
/// use ccstatusline_rust::ansi::strip_sgr;
/// assert_eq!(strip_sgr("\x1b[38;5;178mhigh\x1b[39m!"), "high!");
/// ```
pub fn strip_sgr(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("\x1b[") {
        let parameters = &rest[start + 2..];
        let end = parameters.find(|character: char| !matches!(character, '0'..='9' | ';' | ':')).unwrap_or(parameters.len());
        if parameters[end..].starts_with('m') {
            result.push_str(&rest[..start]);
            rest = &parameters[end + 1..];
        } else {
            result.push_str(&rest[..start + 2]);
            rest = parameters;
        }
    }
    result.push_str(rest);
    result
}

/// Swaps spaces for no-break spaces, which editors such as VS Code do not trim.
pub fn replace_spaces_for_output(text: &str) -> String {
    text.replace(' ', "\u{a0}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_closes_an_open_hyperlink() {
        let line = "\x1b]8;;http://example.com\x1b\\abcdefgh\x1b]8;;\x1b\\";
        assert_eq!(truncate(line, 6, true).unwrap(), "\x1b]8;;http://example.com\x1b\\abc\x1b]8;;\x1b\\...");
    }

    #[test]
    fn truncate_without_ellipsis_and_zero_width() {
        assert_eq!(truncate("abcdef", 3, false).unwrap(), "abc");
        assert_eq!(truncate("abcdef", 0, true).unwrap(), "");
    }

    #[test]
    fn escapes_are_recognised_with_either_terminator() {
        assert_eq!(visible_text("\x1b]8;;u\x07x\x1b]8;;\x07"), "x");
        assert_eq!(visible_text("a\x1b"), "a");
        assert_eq!(visible_text("a\x1b(Bb"), "aBb");
        assert_eq!(visible_text("\x1b]0;unterminated"), "");
        assert_eq!(visible_text("\x1b[38;5;1"), "");
    }

    #[test]
    fn width_declines_unmeasurable_text() {
        assert!(visible_width("\u{4e2d}").is_err());
        assert_eq!(visible_width("\u{2593}\u{2591}").unwrap(), 2);
        assert_eq!(replace_spaces_for_output("a b"), "a\u{a0}b");
    }
}
