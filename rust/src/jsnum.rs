//! JavaScript number semantics the status line's text depends on.

/// `Number.prototype.toFixed`: the decimal closest to `value`, a tie going to
/// the larger magnitude.
///
/// Rust's own formatting is exact but rounds ties to even, so a tie (an exact
/// decimal expansion ending in 5 right after the kept digits) is bumped away
/// from zero by hand.
///
/// ```
/// use ccstatusline_rust::jsnum::to_fixed;
/// assert_eq!(to_fixed(0.25, 1), "0.3");
/// assert_eq!(to_fixed(2.5, 0), "3");
/// assert_eq!(to_fixed(45.449, 1), "45.4");
/// assert_eq!(to_fixed(-0.25, 1), "-0.3");
/// ```
pub fn to_fixed(value: f64, digits: usize) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "NaN".into()
        } else if value > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    let magnitude = value.abs();
    // Past 1e21 JavaScript switches to exponent notation; nothing here formats such values.
    let rounded = format!("{magnitude:.digits$}");
    let exact = format!("{magnitude:.1100}");
    let point = exact.find('.').unwrap_or(exact.len());
    let tail = &exact[(point + 1 + digits).min(exact.len())..];
    let is_tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    let text = if is_tie { round_up(&exact[..(point + 1 + digits).min(exact.len())], digits) } else { rounded };
    // toFixed keeps the sign unless the value itself is zero: (-0.01).toFixed(1) is "-0.0".
    if value < 0.0 {
        format!("-{text}")
    } else {
        text
    }
}

/// Adds one unit in the last place to a truncated decimal string.
fn round_up(truncated: &str, digits: usize) -> String {
    let mut bytes: Vec<u8> = truncated.trim_end_matches('.').bytes().collect();
    let mut index = bytes.len();
    loop {
        if index == 0 {
            bytes.insert(0, b'1');
            break;
        }
        index -= 1;
        match bytes[index] {
            b'.' => continue,
            b'9' => bytes[index] = b'0',
            digit => {
                bytes[index] = digit + 1;
                break;
            }
        }
    }
    let text = String::from_utf8(bytes).unwrap_or_default();
    debug_assert!(digits == 0 || text.contains('.'));
    text
}

/// `Number.parseInt(text, 10)`: leading whitespace, an optional sign, then as
/// many digits as there are. `None` stands for `NaN`.
///
/// ```
/// use ccstatusline_rust::jsnum::parse_int;
/// assert_eq!(parse_int(" 80cols"), Some(80));
/// assert_eq!(parse_int("-3"), Some(-3));
/// assert_eq!(parse_int("x"), None);
/// ```
pub fn parse_int(text: &str) -> Option<i64> {
    let trimmed = text.trim_start();
    let (negative, digits) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let end = digits.bytes().position(|b| !b.is_ascii_digit()).unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    let value = digits[..end].parse::<i64>().ok()?;
    Some(if negative { -value } else { value })
}

/// The legacy `parsePositiveInteger`: [`parse_int`], keeping only values above zero.
pub fn parse_positive_int(text: &str) -> Option<i64> {
    parse_int(text).filter(|value| *value > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_matches_javascript_on_ties_and_carries() {
        assert_eq!(to_fixed(0.5, 0), "1");
        assert_eq!(to_fixed(1.5, 0), "2");
        assert_eq!(to_fixed(9.95, 1), "9.9"); // 9.95 is just under the tie as a double
        assert_eq!(to_fixed(0.125, 2), "0.13");
        assert_eq!(to_fixed(99.5, 0), "100");
        assert_eq!(to_fixed(9.75, 1), "9.8");
        assert_eq!(to_fixed(0.0, 1), "0.0");
        assert_eq!(to_fixed(61.1, 1), "61.1");
        assert_eq!(to_fixed(-0.01, 1), "-0.0");
        assert_eq!(to_fixed(f64::NAN, 1), "NaN");
        assert_eq!(to_fixed(f64::INFINITY, 1), "Infinity");
        assert_eq!(to_fixed(f64::NEG_INFINITY, 1), "-Infinity");
    }

    #[test]
    fn parse_int_follows_javascript() {
        assert_eq!(parse_int("+12"), Some(12));
        assert_eq!(parse_int(""), None);
        assert_eq!(parse_int("-"), None);
        assert_eq!(parse_positive_int("0"), None);
        assert_eq!(parse_positive_int("-4"), None);
        assert_eq!(parse_positive_int("120"), Some(120));
    }
}
