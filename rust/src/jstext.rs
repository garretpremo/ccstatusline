//! JavaScript string semantics the status line's text depends on.

/// Whether `String.prototype.trim` removes the character: JavaScript's white
/// space and line terminators, which differ from Unicode's `White_Space` at
/// U+0085 (kept) and U+FEFF (removed).
fn is_trimmed(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\x0b' | '\x0c' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

/// `String.prototype.trim`.
///
/// ```
/// use ccstatusline_rust::jstext::trim;
/// assert_eq!(trim("\u{feff} a\u{85}\n"), "a\u{85}");
/// ```
pub fn trim(text: &str) -> &str {
    text.trim_matches(is_trimmed)
}

/// `String.prototype.trimStart`.
pub fn trim_start(text: &str) -> &str {
    text.trim_start_matches(is_trimmed)
}

/// `String.prototype.trimEnd`.
pub fn trim_end(text: &str) -> &str {
    text.trim_end_matches(is_trimmed)
}

/// `text.slice(0, units)`: the first `units` UTF-16 code units. `None` when
/// the cut would fall inside a character, which only JavaScript can represent.
///
/// ```
/// use ccstatusline_rust::jstext::utf16_prefix;
/// assert_eq!(utf16_prefix("abc", 2), Some("ab"));
/// assert_eq!(utf16_prefix("a\u{1f600}", 2), None);
/// assert_eq!(utf16_prefix("a\u{1f600}", 3), Some("a\u{1f600}"));
/// ```
pub fn utf16_prefix(text: &str, units: usize) -> Option<&str> {
    let mut taken = 0;
    for (offset, character) in text.char_indices() {
        if taken == units {
            return Some(&text[..offset]);
        }
        taken += character.len_utf16();
        if taken > units {
            return None;
        }
    }
    Some(text)
}
