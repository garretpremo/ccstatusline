//! Columns text takes on screen, counted the way the original counts them:
//! its own display clusters, each measured by the `string-width` package,
//! which splits a cluster into graphemes and gives each zero, one or two
//! columns. The Unicode properties come from [`crate::width_tables`].

use std::cmp::Ordering;

use crate::width_tables::{
    ATTACHES, CONJUNCT_EXTEND, CONSONANT, CONTROL, DEFAULT_IGNORABLE, EMOJI, EMOJI_PRESENTATION, EXTEND, EXTENDED_PICTOGRAPHIC, FLAG_PAIRS, LINKER, MARK,
    PREPEND, RANGES, WIDE,
};

const ZERO_WIDTH_JOINER: char = '\u{200d}';
const KEYCAP: char = '\u{20e3}';
const FIRST_REGIONAL_INDICATOR: u32 = 0x1f1e6;

fn properties(character: char) -> u16 {
    let code = character as u32;
    let found = RANGES.binary_search_by(|&(start, end, _)| {
        if code < start {
            Ordering::Greater
        } else if code > end {
            Ordering::Less
        } else {
            Ordering::Equal
        }
    });
    found.map_or(0, |index| RANGES[index].2)
}

fn has(character: char, property: u16) -> bool {
    properties(character) & property != 0
}

fn is_variation_selector(character: char) -> bool {
    matches!(character, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

fn is_regional_indicator(character: char) -> bool {
    matches!(character, '\u{1f1e6}'..='\u{1f1ff}')
}

fn is_emoji_modifier(character: char) -> bool {
    matches!(character, '\u{1f3fb}'..='\u{1f3ff}')
}

/// Whether the character joins the display cluster before it.
fn extends_cluster(character: char) -> bool {
    is_variation_selector(character) || character == KEYCAP || is_emoji_modifier(character) || has(character, MARK)
}

/// The display cluster at the start of the text: a character with the
/// selectors, marks and modifiers after it, and whatever a zero-width joiner
/// ties on; or a pair of regional indicators.
///
/// ```
/// use ccstatusline_rust::width::cluster;
/// assert_eq!(cluster("e\u{301}x"), "e\u{301}");
/// assert_eq!(cluster("ab"), "a");
/// ```
pub fn cluster(text: &str) -> &str {
    let mut characters = text.chars();
    let Some(first) = characters.next() else {
        return text;
    };
    let mut end = first.len_utf8();
    if is_regional_indicator(first) {
        end += characters.next().filter(|next| is_regional_indicator(*next)).map_or(0, char::len_utf8);
        return &text[..end];
    }
    while let Some(next) = characters.next() {
        if extends_cluster(next) {
            end += next.len_utf8();
        } else if next == ZERO_WIDTH_JOINER {
            end += next.len_utf8() + characters.next().map_or(0, char::len_utf8);
        } else {
            break;
        }
    }
    &text[..end]
}

/// Whether the grapheme holds something the emoji pattern matches: a
/// character that is an emoji on its own, a keycap sequence, or a flag.
fn holds_emoji(grapheme: &str) -> bool {
    let mut rest = grapheme.chars();
    while let Some(character) = rest.next() {
        let mut following = rest.clone();
        let (next, after_next) = (following.next(), following.next());
        let is_keycap = matches!(character, '#' | '*' | '0'..='9') && (next == Some(KEYCAP) || (next == Some('\u{fe0f}') && after_next == Some(KEYCAP)));
        let is_flag = is_regional_indicator(character)
            && next
                .filter(|next| is_regional_indicator(*next))
                .is_some_and(|next| FLAG_PAIRS[(character as u32 - FIRST_REGIONAL_INDICATOR) as usize] & (1 << (next as u32 - FIRST_REGIONAL_INDICATOR)) != 0);
        if has(character, EMOJI) || is_keycap || is_flag {
            return true;
        }
    }
    false
}

/// Columns `string-width` gives one grapheme: it looks at the first
/// character, then at whether the grapheme holds an emoji.
fn grapheme_width(grapheme: &str) -> usize {
    let Some(first) = grapheme.chars().next() else {
        return 0;
    };
    let is_ignored = matches!(
        first as u32,
        0..=0x1f | 0x7f..=0x9f | 0x200b..=0x200f | 0xfeff | 0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe20..=0xfe2f | 0xfe00..=0xfe0f
    );
    if is_ignored || (grapheme.len() == first.len_utf8() && has(first, DEFAULT_IGNORABLE)) {
        0
    } else if holds_emoji(grapheme) || has(first, WIDE) {
        2
    } else {
        1
    }
}

/// Columns `string-width` gives a cluster: the sum over its graphemes, split
/// as `Intl.Segmenter` splits them.
fn string_width(cluster: &str) -> usize {
    let mut width = 0;
    let mut start = 0;
    let mut previous = None;
    // What the rules that look further back than one character need: an
    // emoji, extenders and a joiner; a consonant, then a linker; how many
    // regional indicators in a row.
    let (mut pictograph, mut pictograph_joined) = (false, false);
    let mut conjunct = None;
    let mut indicators = 0;
    for (offset, character) in cluster.char_indices() {
        let flags = properties(character);
        if let Some(previous) = previous {
            let joins = !has(previous, CONTROL)
                && flags & CONTROL == 0
                && (flags & ATTACHES != 0
                    || has(previous, PREPEND)
                    || (flags & CONSONANT != 0 && conjunct == Some(true))
                    || (flags & EXTENDED_PICTOGRAPHIC != 0 && pictograph_joined)
                    || (is_regional_indicator(character) && indicators % 2 == 1));
            if !joins {
                width += grapheme_width(&cluster[start..offset]);
                start = offset;
            }
        }
        pictograph_joined = pictograph && character == ZERO_WIDTH_JOINER;
        pictograph = flags & EXTENDED_PICTOGRAPHIC != 0 || (pictograph && flags & EXTEND != 0);
        conjunct = if flags & CONSONANT != 0 {
            Some(false)
        } else if flags & CONJUNCT_EXTEND != 0 {
            conjunct.map(|linked| linked || flags & LINKER != 0)
        } else {
            None
        };
        indicators = if is_regional_indicator(character) { indicators + 1 } else { 0 };
        previous = Some(character);
    }
    width + grapheme_width(&cluster[start..])
}

/// Columns one display cluster takes.
pub fn cluster_width(cluster: &str) -> usize {
    if cluster.is_empty() || cluster.chars().all(|character| character == ZERO_WIDTH_JOINER || extends_cluster(character)) {
        return 0;
    }
    // A tab is printed as one space.
    if cluster.starts_with('\t') {
        return 1;
    }
    let width = string_width(cluster);
    // A pictograph with nothing asking for emoji presentation is drawn as text.
    let is_drawn_as_emoji = |character: char| {
        character == ZERO_WIDTH_JOINER
            || character == KEYCAP
            || is_variation_selector(character)
            || is_regional_indicator(character)
            || is_emoji_modifier(character)
            || has(character, EMOJI_PRESENTATION)
    };
    if width > 1 && !cluster.chars().any(is_drawn_as_emoji) && cluster.chars().any(|character| has(character, EXTENDED_PICTOGRAPHIC)) {
        return 1;
    }
    width
}

/// Columns text without escape sequences takes.
///
/// ```
/// use ccstatusline_rust::width::text_width;
/// assert_eq!(text_width("ab \u{4e2d}\u{6587}"), 7);
/// assert_eq!(text_width("e\u{301}\u{1f600}"), 3);
/// ```
pub fn text_width(text: &str) -> usize {
    let mut width = 0;
    let mut rest = text;
    while !rest.is_empty() {
        let first = cluster(rest);
        width += cluster_width(first);
        rest = &rest[first.len()..];
    }
    width
}
