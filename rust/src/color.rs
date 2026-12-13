//! Color names and the escape codes they become at each color level.

use crate::unsupported::{unsupported, Fast};

/// The `colorLevel` setting: 0 none, 1 basic 16, 2 256 colors, 3 truecolor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level(pub u8);

/// The palette family a level draws from. Levels 0 and 1 share the basic one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    /// Basic 16 colors (also what level 0 resolves names against).
    Ansi16,
    /// The 256-color palette.
    Ansi256,
    /// 24-bit color.
    Truecolor,
}

impl Level {
    /// The palette family for this level.
    pub fn palette(self) -> Palette {
        match self.0 {
            0 | 1 => Palette::Ansi16,
            3 => Palette::Truecolor,
            _ => Palette::Ansi256,
        }
    }
}

/// A named foreground color: name, basic code, 256-color index, truecolor RGB.
type NamedColor = (&'static str, u8, u8, [u8; 3]);

/// The named foreground colors.
const NAMED: &[NamedColor] = &[
    ("black", 30, 16, [0x00, 0x00, 0x00]),
    ("red", 31, 160, [0xcc, 0x00, 0x00]),
    ("green", 32, 70, [0x4e, 0x9a, 0x06]),
    ("yellow", 33, 178, [0xc4, 0xa0, 0x00]),
    ("blue", 34, 26, [0x34, 0x65, 0xa4]),
    ("magenta", 35, 96, [0x75, 0x50, 0x7b]),
    ("cyan", 36, 30, [0x06, 0x98, 0x9a]),
    ("white", 37, 188, [0xd3, 0xd7, 0xcf]),
    ("brightBlack", 90, 59, [0x55, 0x57, 0x53]),
    ("brightRed", 91, 203, [0xef, 0x29, 0x29]),
    ("brightGreen", 92, 155, [0x8a, 0xe2, 0x34]),
    ("brightYellow", 93, 227, [0xfc, 0xe9, 0x4f]),
    ("brightBlue", 94, 111, [0x72, 0x9f, 0xcf]),
    ("brightMagenta", 95, 140, [0xad, 0x7f, 0xa8]),
    ("brightCyan", 96, 80, [0x34, 0xe2, 0xe2]),
    ("brightWhite", 97, 231, [0xee, 0xee, 0xec]),
];

/// Looks a color name up, taking the `bg`/`bgBright` spellings too.
/// Returns the entry and whether the name was a background spelling.
fn named(name: &str) -> Option<(&'static NamedColor, bool)> {
    if let Some(entry) = NAMED.iter().find(|entry| entry.0 == name) {
        return Some((entry, false));
    }
    let base = name.strip_prefix("bg")?;
    let mut characters = base.chars();
    let first = characters.next()?;
    let foreground: String = first.to_lowercase().chain(characters).collect();
    NAMED.iter().find(|entry| entry.0 == foreground && first.is_ascii_uppercase()).map(|entry| (entry, true))
}

const CUBE_LEVELS: [i32; 6] = [0, 95, 135, 175, 215, 255];

/// The 256-palette color (16..=255) closest to an RGB value.
fn nearest_ansi256(rgb: [u8; 3]) -> u8 {
    let mut nearest = 16u8;
    let mut nearest_distance = i32::MAX;
    for code in 16..=255u8 {
        let [r, g, b] = if code >= 232 {
            let level = 8 + 10 * (i32::from(code) - 232);
            [level, level, level]
        } else {
            let offset = usize::from(code - 16);
            [CUBE_LEVELS[offset / 36], CUBE_LEVELS[(offset / 6) % 6], CUBE_LEVELS[offset % 6]]
        };
        let distance = (r - i32::from(rgb[0])).pow(2) + (g - i32::from(rgb[1])).pow(2) + (b - i32::from(rgb[2])).pow(2);
        if distance < nearest_distance {
            nearest = code;
            nearest_distance = distance;
        }
    }
    nearest
}

/// Checks a color setting is one this port renders: a known name, `ansi256:N`,
/// `hex:RRGGBB`, or the empty string, which names no color. Gradients and
/// anything unrecognised decline.
pub fn check_spec(spec: &str) -> Fast<()> {
    let known = spec.is_empty() || named(spec).is_some() || spec.starts_with("ansi256:") || spec.starts_with("hex:");
    if known {
        Ok(())
    } else {
        unsupported(format!("color {spec:?}"))
    }
}

/// The escape code that selects a color, or an empty string when the level
/// cannot show it. `background` picks the background form for `ansi256:` and
/// `hex:` specs; a named color carries its own side in its name.
///
/// ```
/// use ccstatusline_rust::color::{ansi_code, Level};
/// assert_eq!(ansi_code("cyan", Level(2), false), "\x1b[38;5;30m");
/// assert_eq!(ansi_code("cyan", Level(1), false), "\x1b[36m");
/// assert_eq!(ansi_code("cyan", Level(3), false), "\x1b[38;2;6;152;154m");
/// assert_eq!(ansi_code("cyan", Level(0), false), "");
/// assert_eq!(ansi_code("bgRed", Level(2), true), "\x1b[48;5;160m");
/// assert_eq!(ansi_code("hex:ff8800", Level(2), false), "\x1b[38;5;208m");
/// ```
pub fn ansi_code(spec: &str, level: Level, background: bool) -> String {
    let palette = level.palette();
    let extended = if background { 48 } else { 38 };
    if let Some(code) = spec.strip_prefix("ansi256:") {
        return match (palette, crate::jsnum::parse_int(code)) {
            (Palette::Ansi16, _) => String::new(),
            (_, Some(code)) if (0..=255).contains(&code) => format!("\x1b[{extended};5;{code}m"),
            _ => String::new(),
        };
    }
    if let Some(hex) = spec.strip_prefix("hex:") {
        let valid = hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
        if palette == Palette::Ansi16 || !valid {
            return String::new();
        }
        let channel = |start: usize| u8::from_str_radix(&hex[start..start + 2], 16).unwrap_or(0);
        let rgb = [channel(0), channel(2), channel(4)];
        return match palette {
            Palette::Ansi256 => format!("\x1b[{extended};5;{}m", nearest_ansi256(rgb)),
            _ => format!("\x1b[{extended};2;{};{};{}m", rgb[0], rgb[1], rgb[2]),
        };
    }
    let Some((entry, is_background_name)) = named(spec) else {
        return String::new();
    };
    let side = if is_background_name { 48 } else { 38 };
    match level.0 {
        0 => String::new(),
        1 => format!("\x1b[{}m", u16::from(entry.1) + if is_background_name { 10 } else { 0 }),
        3 => format!("\x1b[{side};2;{};{};{}m", entry.3[0], entry.3[1], entry.3[2]),
        _ => format!("\x1b[{side};5;{}m", entry.2),
    }
}

/// How a widget's text is dimmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dim {
    /// Not dimmed.
    #[default]
    Off,
    /// The whole text.
    On,
    /// Only spans in parentheses.
    Parens,
}

/// A foreground/background/weight combination to wrap text in.
#[derive(Debug, Clone, Copy, Default)]
pub struct Style<'a> {
    /// Foreground color spec.
    pub foreground: Option<&'a str>,
    /// Background color spec.
    pub background: Option<&'a str>,
    /// Bold weight.
    pub bold: bool,
    /// Dimming.
    pub dim: Dim,
    /// The text colors some runs itself; the foreground resumes after each.
    pub keep_colored_runs: bool,
}

/// Dims each innermost `(...)` span, restoring bold after it when asked.
fn apply_parens_dim(text: &str, bold: bool) -> String {
    let reset = if bold { "\x1b[22;1m" } else { "\x1b[22m" };
    let mut result = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        match after.find(['(', ')']) {
            Some(end) if after[end..].starts_with(')') => {
                result.push_str(&rest[..open]);
                result.push_str("\x1b[2m");
                result.push_str(&rest[open..open + end + 2]);
                result.push_str(reset);
                rest = &rest[open + end + 2..];
            }
            Some(end) => {
                result.push_str(&rest[..open + 1 + end]);
                rest = &rest[open + 1 + end..];
            }
            None => break,
        }
    }
    result.push_str(rest);
    result
}

/// Wraps text in the codes for a style, each with the reset that undoes only it.
///
/// ```
/// use ccstatusline_rust::color::{apply, Level, Style};
/// let style = Style { foreground: Some("red"), bold: true, ..Style::default() };
/// assert_eq!(apply("x", style, Level(2)), "\x1b[1m\x1b[38;5;160mx\x1b[39m\x1b[22m");
/// assert_eq!(apply("x", Style::default(), Level(2)), "x");
/// ```
pub fn apply(text: &str, style: Style<'_>, level: Level) -> String {
    let foreground = style.foreground.filter(|spec| !spec.is_empty());
    let background = style.background.filter(|spec| !spec.is_empty());
    let mut styled = if style.dim == Dim::Parens { apply_parens_dim(text, style.bold) } else { text.to_string() };
    if foreground.is_none() && background.is_none() && !style.bold && style.dim != Dim::On {
        return styled;
    }

    let mut prefix = String::new();
    let mut suffix = String::new();
    if style.bold {
        prefix.push_str("\x1b[1m");
    }
    if style.dim == Dim::On {
        prefix.push_str("\x1b[2m");
    }
    if style.bold || style.dim == Dim::On {
        suffix.push_str("\x1b[22m");
    }
    let background_code = background.map(|spec| ansi_code(spec, level, true)).unwrap_or_default();
    if !background_code.is_empty() {
        prefix.push_str(&background_code);
        suffix.insert_str(0, "\x1b[49m");
    }
    if let Some(spec) = foreground {
        let code = ansi_code(spec, level, false);
        if !code.is_empty() {
            prefix.push_str(&code);
            suffix.insert_str(0, "\x1b[39m");
            if style.keep_colored_runs {
                styled = styled.replace("\x1b[39m", &code);
            }
        }
    }
    prefix + &styled + &suffix
}

/// `chalk.reset(text)` at the given level.
pub fn chalk_reset(text: &str, level: Level) -> String {
    if level.0 == 0 || text.is_empty() {
        text.to_string()
    } else {
        format!("\x1b[0m{text}\x1b[0m")
    }
}

/// `chalk.gray(text)` at the given level.
pub fn chalk_gray(text: &str, level: Level) -> String {
    if level.0 == 0 || text.is_empty() {
        text.to_string()
    } else {
        format!("\x1b[90m{text}\x1b[39m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_colors_at_every_level() {
        assert_eq!(ansi_code("brightBlack", Level(1), false), "\x1b[90m");
        assert_eq!(ansi_code("bgBrightRed", Level(1), true), "\x1b[101m");
        assert_eq!(ansi_code("bgBlue", Level(3), true), "\x1b[48;2;52;101;164m");
        assert_eq!(ansi_code("nope", Level(2), false), "");
        assert_eq!(ansi_code("bgnope", Level(2), false), "");
    }

    #[test]
    fn custom_colors_respect_the_level() {
        assert_eq!(ansi_code("ansi256:208", Level(2), false), "\x1b[38;5;208m");
        assert_eq!(ansi_code("ansi256:208", Level(3), true), "\x1b[48;5;208m");
        assert_eq!(ansi_code("ansi256:208", Level(1), false), "");
        assert_eq!(ansi_code("ansi256:999", Level(2), false), "");
        assert_eq!(ansi_code("hex:102030", Level(3), false), "\x1b[38;2;16;32;48m");
        assert_eq!(ansi_code("hex:zzzzzz", Level(3), false), "");
        assert_eq!(ansi_code("hex:808080", Level(2), false), "\x1b[38;5;244m");
        assert_eq!(ansi_code("hex:102030", Level(0), false), "");
    }

    #[test]
    fn spec_check_declines_gradients() {
        assert!(check_spec("gradient:rainbow").is_err());
        assert!(check_spec("bgCyan").is_ok());
        assert!(check_spec("hex:000000").is_ok());
        assert!(check_spec("").is_ok());
        assert!(check_spec("nope").is_err());
    }

    #[test]
    fn style_wrapping_orders_resets() {
        let style = Style { foreground: Some("cyan"), background: Some("bgRed"), bold: true, dim: Dim::On, keep_colored_runs: false };
        assert_eq!(apply("x", style, Level(2)), "\x1b[1m\x1b[2m\x1b[48;5;160m\x1b[38;5;30mx\x1b[39m\x1b[49m\x1b[22m");
        let runs = Style { foreground: Some("cyan"), keep_colored_runs: true, ..Style::default() };
        assert_eq!(apply("a\x1b[31mb\x1b[39mc", runs, Level(2)), "\x1b[38;5;30ma\x1b[31mb\x1b[38;5;30mc\x1b[39m");
    }

    #[test]
    fn parens_dim_takes_innermost_spans() {
        let style = Style { dim: Dim::Parens, ..Style::default() };
        assert_eq!(apply("a (b) c", style, Level(2)), "a \x1b[2m(b)\x1b[22m c");
        assert_eq!(apply("((x)", style, Level(2)), "(\x1b[2m(x)\x1b[22m");
        assert_eq!(apply("(open", style, Level(2)), "(open");
        let bold = Style { dim: Dim::Parens, bold: true, ..Style::default() };
        assert_eq!(apply("(b)", bold, Level(2)), "\x1b[1m\x1b[2m(b)\x1b[22;1m\x1b[22m");
    }

    #[test]
    fn chalk_helpers() {
        assert_eq!(chalk_reset(" ", Level(2)), "\x1b[0m \x1b[0m");
        assert_eq!(chalk_reset(" ", Level(0)), " ");
        assert_eq!(chalk_gray(" | ", Level(1)), "\x1b[90m | \x1b[39m");
    }
}
