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

/// `String(value)`: the shortest digits that read back as the same number,
/// written out in full between 1e-7 and 1e21 and with an exponent beyond.
///
/// ```
/// use ccstatusline_rust::jsnum::number_to_string;
/// assert_eq!(number_to_string(1000.0), "1000");
/// assert_eq!(number_to_string(0.1), "0.1");
/// assert_eq!(number_to_string(1e21), "1e+21");
/// assert_eq!(number_to_string(-1.5e-7), "-1.5e-7");
/// ```
pub fn number_to_string(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    if !value.is_finite() {
        return to_fixed(value, 0);
    }
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let mut digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    // Exactly halfway between two shortest candidates, JavaScript takes the
    // even one where Rust rounds up. Only numbers of 15 digits or more can tie.
    let last = digits.as_bytes()[digits.len() - 1];
    if digits.len() >= 15 && last % 2 == 1 {
        let even = format!("{}{}", &digits[..digits.len() - 1], char::from(last - 1));
        let exact: String = format!("{:.800e}", value.abs()).chars().take_while(|character| *character != 'e').filter(char::is_ascii_digit).collect();
        if exact.strip_prefix(&even).is_some_and(|rest| rest.starts_with('5') && rest[1..].bytes().all(|digit| digit == b'0')) {
            digits = even;
        }
    }
    let count = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let point = exponent.parse::<i32>().unwrap_or(0) + 1;
    let zeros = |count: i32| "0".repeat(usize::try_from(count).unwrap_or(0));
    let text = if (count..=21).contains(&point) {
        format!("{digits}{}", zeros(point - count))
    } else if (1..=21).contains(&point) {
        let (whole, fraction) = digits.split_at(usize::try_from(point).unwrap_or(0));
        format!("{whole}.{fraction}")
    } else if (-5..=0).contains(&point) {
        format!("0.{}{digits}", zeros(-point))
    } else {
        let sign = if point < 1 { '-' } else { '+' };
        let (first, rest) = digits.split_at(1);
        let separator = if rest.is_empty() { "" } else { "." };
        format!("{first}{separator}{rest}e{sign}{}", (point - 1).abs())
    };
    if value < 0.0 {
        format!("-{text}")
    } else {
        text
    }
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
    let trimmed = crate::jstext::trim_start(text);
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
