//! Measuring, cutting and cleaning text that carries escape sequences.
//!
//! The Node original measures any Unicode text with the `string-width`
//! package. This port only vouches for text it can measure identically:
//! printable ASCII, control characters, and the handful of one-column glyphs
//! its own widgets draw. Anything else becomes an [`Unsupported`], which sends
//! the render to the original.

use crate::jsnum::parse_int;
use crate::unsupported::{unsupported, Fast};
use crate::width::{cluster, cluster_width, text_width};

const ESC: char = '\x1b';
const BEL: char = '\x07';
const C1_CSI: char = '\u{9b}';
const C1_OSC: char = '\u{9d}';
const ST: char = '\u{9c}';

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

/// How an OSC 8 hyperlink sequence ended, which its closing sequence repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminator {
    Bel,
    St,
}

/// What an OSC 8 sequence does to the hyperlink state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Open(Terminator),
    Close,
}

/// An escape sequence found in a line.
struct Escape<'a> {
    sequence: &'a str,
    link: Option<Link>,
}

fn plain(sequence: &str) -> Escape<'_> {
    Escape { sequence, link: None }
}

/// A CSI sequence: everything up to its final byte, or the rest of the text.
fn parse_csi(rest: &str, body_start: usize) -> Escape<'_> {
    let end = rest[body_start..]
        .char_indices()
        .find(|(_, character)| ('\x40'..='\x7e').contains(character))
        .map_or(rest.len(), |(offset, _)| body_start + offset + 1);
    plain(&rest[..end])
}

/// An OSC string: everything up to BEL, ST or `ESC `, or the rest of the text.
fn parse_osc(rest: &str, body_start: usize) -> Escape<'_> {
    let body = &rest[body_start..];
    for (offset, character) in body.char_indices() {
        let (terminator, length) = match character {
            BEL => (Terminator::Bel, 1),
            ST => (Terminator::St, ST.len_utf8()),
            ESC if body[offset + 1..].starts_with('\\') => (Terminator::St, 2),
            _ => continue,
        };
        return Escape { sequence: &rest[..body_start + offset + length], link: link_action(&body[..offset], terminator) };
    }
    plain(rest)
}

/// Whether an OSC body opens or closes a hyperlink.
fn link_action(body: &str, terminator: Terminator) -> Option<Link> {
    let parameters = body.strip_prefix("8;")?;
    let url = &parameters[parameters.find(';')? + 1..];
    Some(if url.is_empty() { Link::Close } else { Link::Open(terminator) })
}

fn is_intermediate(character: char) -> bool {
    ('\x20'..='\x2f').contains(&character)
}

/// ESC followed by something other than `[` or `]`: a DCS, SOS, PM or APC
/// string up to its terminator, a charset selection such as `ESC ( B`, or a
/// two-character sequence such as `ESC 7`.
///
/// The original cuts a two-character sequence after one UTF-16 unit, splitting
/// a character outside the Basic Multilingual Plane; callers that take text
/// from outside check for that with [`splits_a_character`].
fn parse_other(rest: &str, next: char) -> &str {
    let after = ESC.len_utf8() + next.len_utf8();
    if matches!(next, 'P' | 'X' | '^' | '_') {
        for (offset, character) in rest[after..].char_indices() {
            let end = after + offset;
            match character {
                BEL | ST => return &rest[..end + character.len_utf8()],
                ESC => return &rest[..if rest[end + 1..].starts_with('\\') { end + 2 } else { end }],
                _ => {}
            }
        }
        return rest;
    }
    if is_intermediate(next) {
        let mut end = after + rest[after..].chars().take_while(|character| is_intermediate(*character)).count();
        if rest[end..].starts_with(|character| ('\x30'..='\x7e').contains(&character)) {
            end += 1;
        }
        return &rest[..end];
    }
    &rest[..after]
}

/// Parses the escape sequence starting at byte `index`, if one starts there:
/// introduced by ESC, or by the 8-bit CSI or OSC.
fn parse_escape(text: &str, index: usize) -> Option<Escape<'_>> {
    let rest = &text[index..];
    let mut characters = rest.chars();
    match characters.next()? {
        ESC => Some(match characters.next() {
            Some('[') => parse_csi(rest, 2),
            Some(']') => parse_osc(rest, 2),
            Some(next) => plain(parse_other(rest, next)),
            None => plain(rest),
        }),
        C1_CSI => Some(parse_csi(rest, C1_CSI.len_utf8())),
        C1_OSC => Some(parse_osc(rest, C1_OSC.len_utf8())),
        _ => None,
    }
}

/// Whether the text holds ESC right before a character outside the Basic
/// Multilingual Plane, which the original's escape parsing cuts in two.
pub fn splits_a_character(text: &str) -> bool {
    text.match_indices(ESC).any(|(index, _)| text[index + 1..].starts_with(|character: char| character.len_utf16() == 2))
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
        let first = text[index..].chars().next().map_or(1, char::len_utf8);
        let run_end = text[index + first..].find([ESC, C1_CSI, C1_OSC]).map_or(text.len(), |offset| index + first + offset);
        result.push_str(&text[index..run_end]);
        index = run_end;
    }
    result
}

/// Columns the text takes on screen, escape sequences excluded.
///
/// ```
/// use ccstatusline_rust::ansi::visible_width;
/// assert_eq!(visible_width("\x1b[1mab\x1b[22m c"), 4);
/// ```
pub fn visible_width(text: &str) -> usize {
    text_width(&visible_text(text))
}

/// Cuts a styled line to `max_width` columns, ending it with `...` when
/// `ellipsis` is set and closing a hyperlink left open by the cut.
///
/// ```
/// use ccstatusline_rust::ansi::truncate;
/// assert_eq!(truncate("\x1b[31mabcdef\x1b[39m", 5.0, true), "\x1b[31mab...");
/// assert_eq!(truncate("abc", 5.0, true), "abc");
/// assert_eq!(truncate("abcdef", 2.0, true), "..");
/// ```
pub fn truncate(text: &str, max_width: f64, ellipsis: bool) -> String {
    if max_width <= 0.0 {
        return String::new();
    }
    if visible_width(text) as f64 <= max_width {
        return text.to_string();
    }
    let ellipsis_width = if ellipsis { 3.0 } else { 0.0 };
    if ellipsis && max_width <= ellipsis_width {
        return ".".repeat(max_width as usize);
    }

    let target = (max_width - ellipsis_width).max(0.0);
    let mut output = String::with_capacity(text.len());
    let mut width = 0;
    let mut index = 0;
    let mut open_link = None;
    let mut cut = false;
    // Copies the escape sequence at `index`, if there is one, tracking the open hyperlink.
    let mut copy_escape = |index: &mut usize, output: &mut String| {
        let Some(escape) = parse_escape(text, *index) else {
            return false;
        };
        output.push_str(escape.sequence);
        *index += escape.sequence.len();
        open_link = match escape.link {
            Some(Link::Open(terminator)) => Some(terminator),
            Some(Link::Close) => None,
            None => open_link,
        };
        true
    };
    // Clusters are found in the text without its escapes, as the width is:
    // one that straddles an escape must not be measured as two.
    let visible = visible_text(text);
    let mut visible_index = 0;
    while index < text.len() {
        if copy_escape(&mut index, &mut output) {
            continue;
        }
        let cluster = cluster(&visible[visible_index..]);
        if cluster.is_empty() {
            break;
        }
        let columns = cluster_width(cluster);
        if (width + columns) as f64 > target {
            cut = true;
            break;
        }
        let mut remaining = cluster.chars().count();
        while remaining > 0 && index < text.len() {
            if copy_escape(&mut index, &mut output) {
                continue;
            }
            let Some(character) = text[index..].chars().next() else {
                break;
            };
            output.push(character);
            index += character.len_utf8();
            remaining -= 1;
        }
        width += columns;
        visible_index += cluster.len();
    }
    if !cut {
        return text.to_string();
    }
    match open_link {
        Some(Terminator::Bel) => output.push_str("\x1b]8;;\x07"),
        Some(Terminator::St) => output.push_str("\x1b]8;;\x1b\\"),
        None => {}
    }
    if ellipsis {
        output.push_str("...");
    }
    output
}

/// Length of the color code at the start of `text`: `ESC [` or the 8-bit
/// CSI, parameters separated by `;` or `:`, then `m`.
fn sgr_length(text: &str) -> Option<usize> {
    let introducer = if text.starts_with("\x1b[") {
        2
    } else if text.starts_with(C1_CSI) {
        C1_CSI.len_utf8()
    } else {
        return None;
    };
    let parameters = &text[introducer..];
    let end = parameters.find(|character: char| !matches!(character, '0'..='9' | ';' | ':')).unwrap_or(parameters.len());
    parameters[end..].starts_with('m').then_some(introducer + end + 1)
}

/// The text with each color code replaced by what `replacement` returns for it.
fn replace_sgr(text: &str, mut replacement: impl FnMut(&str) -> String) -> String {
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while let Some(offset) = text[index..].find([ESC, C1_CSI]) {
        let start = index + offset;
        result.push_str(&text[index..start]);
        let length = match sgr_length(&text[start..]) {
            Some(length) => {
                result.push_str(&replacement(&text[start..start + length]));
                length
            }
            None => {
                let length = text[start..].chars().next().map_or(1, char::len_utf8);
                result.push_str(&text[start..start + length]);
                length
            }
        };
        index = start + length;
    }
    result.push_str(&text[index..]);
    result
}

/// The text without its color and attribute codes.
///
/// ```
/// use ccstatusline_rust::ansi::strip_sgr;
/// assert_eq!(strip_sgr("\x1b[38;5;178mhigh\x1b[39m!"), "high!");
/// ```
pub fn strip_sgr(text: &str) -> String {
    replace_sgr(text, |_| String::new())
}

/// What one color code clears: the background, bold, dim. A later parameter
/// that sets an attribute again overrides an earlier reset, and the arguments
/// of an extended color (`38;5;n`, `48;2;r;g;b`) are skipped.
fn sgr_clears(sequence: &str) -> (bool, bool, bool) {
    let introducer = if sequence.starts_with(C1_CSI) { C1_CSI.len_utf8() } else { 2 };
    let fields: Vec<&str> = sequence[introducer..sequence.len() - 1].split(';').collect();
    let parameters: Vec<Option<i64>> = fields.iter().map(|field| parse_int(if field.is_empty() { "0" } else { field })).collect();
    let (mut background, mut bold, mut dim) = (false, false, false);
    let mut index = 0;
    while index < parameters.len() {
        if let Some(parameter) = parameters[index] {
            match parameter {
                0 => (background, bold, dim) = (true, true, true),
                49 => background = true,
                40..=48 | 100..=107 => background = false,
                22 => (bold, dim) = (true, true),
                1 => bold = false,
                2 => dim = false,
                _ => {}
            }
            if matches!(parameter, 38 | 48 | 58) && !fields[index].contains(':') {
                index += if parameters.get(index + 1) == Some(&Some(5)) { 2 } else { 4 };
            }
        }
        index += 1;
    }
    (background, bold, dim)
}

/// Re-applies a widget's own background, bold and dim after each color code
/// in its text that clears them.
///
/// ```
/// use ccstatusline_rust::ansi::restore_style_after_resets;
/// assert_eq!(restore_style_after_resets("a\x1b[0mb", "\x1b[41m", true, false), "a\x1b[0m\x1b[1m\x1b[41mb");
/// ```
pub fn restore_style_after_resets(text: &str, background: &str, bold: bool, dim: bool) -> String {
    if background.is_empty() && !bold && !dim {
        return text.to_string();
    }
    replace_sgr(text, |sequence| {
        let (clears_background, clears_bold, clears_dim) = sgr_clears(sequence);
        let mut restored = sequence.to_string();
        if bold && clears_bold {
            restored.push_str("\x1b[1m");
        }
        if dim && clears_dim {
            restored.push_str("\x1b[2m");
        }
        if clears_background {
            restored.push_str(background);
        }
        restored
    })
}

/// Control characters a terminal could act on: everything in C0 but the
/// newline, DEL, and the 8-bit C1 range.
fn is_dropped_control(character: char) -> bool {
    character.is_control() && character != '\n'
}

/// The 7-bit introducer an 8-bit C1 control stands for.
fn c1_introducer(character: char) -> Option<char> {
    Some(match character {
        '\u{90}' => 'P',
        '\u{98}' => 'X',
        C1_CSI => '[',
        C1_OSC => ']',
        '\u{9e}' => '^',
        '\u{9f}' => '_',
        _ => return None,
    })
}

fn starts_sequence(character: char) -> bool {
    character == ESC || c1_introducer(character).is_some()
}

/// Length of the hyperlink sequence at the start of `text`: OSC 8, plain
/// parameters, a URI without spaces or control characters, a terminator.
fn osc8_length(text: &str) -> Option<usize> {
    let introducer = if text.starts_with("\x1b]") {
        2
    } else if text.starts_with(C1_OSC) {
        C1_OSC.len_utf8()
    } else {
        return None;
    };
    let parameters = text[introducer..].strip_prefix("8;")?;
    let parameters_end = parameters.find(|character: char| !(character.is_ascii_alphanumeric() || "=:_.-".contains(character)))?;
    let uri = parameters[parameters_end..].strip_prefix(';')?;
    let uri_end = uri.find(|character: char| character <= ' ' || character.is_control()).unwrap_or(uri.len());
    let terminator = if uri[uri_end..].starts_with("\x1b\\") {
        2
    } else if uri[uri_end..].starts_with(ST) {
        ST.len_utf8()
    } else if uri[uri_end..].starts_with(BEL) {
        1
    } else {
        return None;
    };
    Some(text.len() - uri.len() + uri_end + terminator)
}

/// A kept sequence in its 7-bit form.
fn to_seven_bit(sequence: &str) -> String {
    let first = sequence.chars().next().unwrap_or(ESC);
    let mut result = match c1_introducer(first) {
        Some(introducer) => format!("{ESC}{introducer}{}", &sequence[first.len_utf8()..]),
        None => sequence.to_string(),
    };
    if result.ends_with(ST) {
        result.truncate(result.len() - ST.len_utf8());
        result.push_str("\x1b\\");
    }
    result
}

/// Where the escape sequence starting at `index` ends.
fn skip_escape(text: &str, index: usize) -> usize {
    let rest = &text[index..];
    let mut characters = rest.chars();
    let Some(first) = characters.next() else {
        return text.len();
    };
    let c1 = c1_introducer(first);
    let Some(introducer) = c1.or_else(|| characters.next()) else {
        return index + first.len_utf8();
    };
    let body_start = if c1.is_some() { first.len_utf8() } else { first.len_utf8() + introducer.len_utf8() };
    let body = &rest[body_start..];
    if introducer == '[' {
        let mut end = body.chars().take_while(|character| ('\x20'..='\x3f').contains(character)).count();
        if body[end..].starts_with(|character| ('\x40'..='\x7e').contains(&character)) {
            end += 1;
        }
        return index + body_start + end;
    }
    if matches!(introducer, ']' | 'P' | 'X' | '^' | '_') {
        for (offset, character) in body.char_indices() {
            match character {
                BEL | ST => return index + body_start + offset + character.len_utf8(),
                ESC => return index + body_start + offset + if body[offset + 1..].starts_with('\\') { 2 } else { 0 },
                _ => {}
            }
        }
        return text.len();
    }
    if is_intermediate(introducer) {
        let mut end = body.chars().take_while(|character| is_intermediate(*character)).count();
        if body[end..].starts_with(|character| ('\x30'..='\x7e').contains(&character)) {
            end += 1;
        }
        return index + body_start + end;
    }
    index + body_start
}

/// The text with every control character and escape sequence removed, except
/// newlines, color codes, and hyperlinks whose URI is safe to print. Kept
/// sequences come out in their 7-bit form, and a tab as a space.
///
/// ```
/// use ccstatusline_rust::ansi::sanitize;
/// assert_eq!(sanitize("a\x1b[2Jb\x1b[31mc\td\x07"), "ab\x1b[31mc d");
/// ```
pub fn sanitize(text: &str) -> String {
    if !text.contains(is_dropped_control) {
        return text.to_string();
    }
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with(starts_sequence) {
            match sgr_length(rest).or_else(|| osc8_length(rest)) {
                Some(length) => {
                    result.push_str(&to_seven_bit(&rest[..length]));
                    index += length;
                }
                None => index = skip_escape(text, index),
            }
            continue;
        }
        let end = rest.find(starts_sequence).unwrap_or(rest.len());
        result.extend(rest[..end].chars().filter_map(|character| match character {
            '\t' => Some(' '),
            character if is_dropped_control(character) => None,
            character => Some(character),
        }));
        index += end;
    }
    result
}

/// A Nerd Font icon: a Private Use Area character other than the Powerline
/// separators, which are drawn one cell wide.
fn is_icon(character: char) -> bool {
    matches!(character, '\u{e000}'..='\u{e0af}' | '\u{e0d8}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

/// Length of the hyperlink sequence at the start of `text`, as the output
/// pass reads one: OSC 8, anything but BEL or ESC, then BEL or `ESC \`.
fn output_link_length(text: &str) -> Option<usize> {
    let body = text.strip_prefix("\x1b]8;")?;
    let end = body.find([BEL, ESC])?;
    let terminator = if body[end..].starts_with(BEL) { 1 } else { body[end..].starts_with("\x1b\\").then_some(2)? };
    Some(text.len() - body.len() + end + terminator)
}

/// Swaps spaces for characters editors such as VS Code do not trim: a
/// no-break space, or an en space right after an icon (color codes and
/// hyperlinks aside), which terminals need to draw the icon two cells wide.
pub fn replace_spaces_for_output(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        let mut end = character.len_utf8();
        if is_icon(character) {
            while let Some(length) = sgr_length(&rest[end..]).filter(|_| rest[end..].starts_with(ESC)).or_else(|| output_link_length(&rest[end..])) {
                end += length;
            }
            if rest[end..].starts_with(' ') {
                result.push_str(&rest[..end]);
                result.push('\u{2002}');
                rest = &rest[end + 1..];
                continue;
            }
            end = character.len_utf8();
        }
        result.push(if character == ' ' { '\u{a0}' } else { character });
        rest = &rest[end..];
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_closes_an_open_hyperlink_the_way_it_was_opened() {
        let line = "\x1b]8;;http://example.com\x1b\\abcdefgh\x1b]8;;\x1b\\";
        assert_eq!(truncate(line, 6.0, true), "\x1b]8;;http://example.com\x1b\\abc\x1b]8;;\x1b\\...");
        assert_eq!(truncate("\x1b]8;;http://x\x07abcdefgh", 6.0, true), "\x1b]8;;http://x\x07abc\x1b]8;;\x07...");
    }

    #[test]
    fn truncate_without_ellipsis_fractional_and_zero_width() {
        assert_eq!(truncate("abcdef", 3.0, false), "abc");
        assert_eq!(truncate("abcdef", 0.0, true), "");
        assert_eq!(truncate("abcdef", 2.9, true), "..");
        assert_eq!(truncate("abcdef", 4.5, true), "a...");
        assert_eq!(truncate("a\x1b[0m\nb", 9.0, true), "a\x1b[0m\nb");
    }

    #[test]
    fn escapes_are_recognised_in_every_form() {
        assert_eq!(visible_text("\x1b]8;;u\x07x\x1b]8;;\x07"), "x");
        assert_eq!(visible_text("a\x1b"), "a");
        assert_eq!(visible_text("a\x1b(Bb"), "ab");
        assert_eq!(visible_text("a\x1b(b"), "a");
        assert_eq!(visible_text("a\x1b7b"), "ab");
        assert_eq!(visible_text("\x1b]0;unterminated"), "");
        assert_eq!(visible_text("\x1b[38;5;1"), "");
        assert_eq!(visible_text("a\x1bPq\x1b\\b\x1b^x\x07c\x1b_y\x1b[1md"), "abcd");
        assert_eq!(visible_text("a\u{9b}31mb\u{9d}0;t\u{9c}c"), "abc");
        assert!(splits_a_character("a\x1b\u{1f600}") && !splits_a_character("\x1b[1m\u{1f600}"));
    }

    #[test]
    fn width_counts_controls_as_nothing_and_wide_text_as_two() {
        assert_eq!(visible_width("\u{4e2d}"), 2);
        assert_eq!(visible_width("\u{2593}\u{2591}"), 2);
        assert_eq!(visible_width("a\tb\nc\x07\u{7f}"), 4);
        assert_eq!(replace_spaces_for_output("a b"), "a\u{a0}b");
        assert_eq!(replace_spaces_for_output("\u{f101} a \u{e0b0} b"), "\u{f101}\u{2002}a\u{a0}\u{e0b0}\u{a0}b");
        assert_eq!(replace_spaces_for_output("\u{f101}\x1b[0m\x1b]8;;x\x07 a"), "\u{f101}\x1b[0m\x1b]8;;x\x07\u{2002}a");
    }

    #[test]
    fn sgr_codes_strip_in_both_forms() {
        assert_eq!(strip_sgr("a\u{9b}1;31mb\x1b[2Kc\x1b[38:5:1md"), "ab\x1b[2Kcd");
    }

    #[test]
    fn resets_restore_only_what_they_clear() {
        let restore = |text| restore_style_after_resets(text, "\x1b[44m", true, true);
        assert_eq!(restore("\x1b[0m"), "\x1b[0m\x1b[1m\x1b[2m\x1b[44m");
        assert_eq!(restore("\x1b[m"), "\x1b[m\x1b[1m\x1b[2m\x1b[44m");
        assert_eq!(restore("\x1b[22m"), "\x1b[22m\x1b[1m\x1b[2m");
        assert_eq!(restore("\x1b[49m"), "\x1b[49m\x1b[44m");
        assert_eq!(restore("\x1b[0;1;41m"), "\x1b[0;1;41m\x1b[2m");
        assert_eq!(restore("\x1b[38;5;0m\x1b[48;2;0;0;0m\x1b[38;2;0;49;22m"), "\x1b[38;5;0m\x1b[48;2;0;0;0m\x1b[38;2;0;49;22m");
        assert_eq!(restore("\x1b[38:5:1;0m"), "\x1b[38:5:1;0m\x1b[1m\x1b[2m\x1b[44m");
        assert_eq!(restore_style_after_resets("\x1b[0m", "", false, false), "\x1b[0m");
    }

    #[test]
    fn sanitize_keeps_colors_and_safe_links_only() {
        assert_eq!(sanitize("plain"), "plain");
        assert_eq!(sanitize("a\nb\rc"), "a\nbc");
        assert_eq!(sanitize("\u{9b}31mred\u{9b}0m"), "\x1b[31mred\x1b[0m");
        assert_eq!(sanitize("\x1b]8;;http://x\x07l\u{9d}8;;\u{9c}"), "\x1b]8;;http://x\x07l\x1b]8;;\x1b\\");
        assert_eq!(sanitize("\x1b]8;;http://x y\x07l"), "l");
        assert_eq!(sanitize("a\x1b]52;c;xyz\x07b\x1bPq\x1b\\c\x1b(Bd\x1b#8e\x1b7f\x1b"), "abcdef");
        assert_eq!(sanitize("a\x1b[?25lb\x1b[1;2"), "ab");
        assert_eq!(sanitize("a\u{90}x\u{9c}b\u{98}y\x1bc"), "ab");
    }
}
