//! Timestamps as the transcript writes them.

/// Days from 1970-01-01 to a civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// `new Date(ms).toISOString()` for a year of four digits; `None` otherwise.
///
/// ```
/// use ccstatusline_rust::transcript::time::format_iso_utc_ms;
/// assert_eq!(format_iso_utc_ms(1_796_240_000_123).as_deref(), Some("2026-12-02T19:33:20.123Z"));
/// ```
pub fn format_iso_utc_ms(ms: i64) -> Option<String> {
    let (days, in_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Civil date from days since the epoch (proleptic Gregorian).
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (0..=9999)
        .contains(&year)
        .then(|| format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z", in_day / 3_600_000, in_day / 60_000 % 60, in_day / 1000 % 60, in_day % 1000))
}

fn digits(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())).then(|| text.parse().ok()).flatten()
}

/// Milliseconds since the Unix epoch for an ISO 8601 timestamp of the form
/// `YYYY-MM-DDTHH:MM:SS[.f...](Z|±HH:MM)`, which is what `Date.parse` returns
/// for it: fractional digits past the third are dropped, not rounded.
/// `None` for any other form, including ones `Date.parse` would accept.
///
/// ```
/// use ccstatusline_rust::transcript::time::parse_iso_utc_ms;
/// assert_eq!(parse_iso_utc_ms("1970-01-01T00:00:01.500Z"), Some(1500));
/// assert_eq!(parse_iso_utc_ms("2026-12-02T19:33:20Z"), Some(1_796_240_000_000));
/// assert_eq!(parse_iso_utc_ms("2026-12-02 19:33:20"), None);
/// ```
pub fn parse_iso_utc_ms(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || !text.is_ascii() || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let (year, month, day) = (digits(&text[0..4])?, digits(&text[5..7])?, digits(&text[8..10])?);
    let (hour, minute, second) = (digits(&text[11..13])?, digits(&text[14..16])?, digits(&text[17..19])?);
    let rest = &text[19..];
    let fraction_length = rest.strip_prefix('.').map_or(0, |fraction| fraction.bytes().take_while(u8::is_ascii_digit).count());
    let (millis, zone) = match rest.strip_prefix('.') {
        Some(_) if fraction_length == 0 => return None,
        Some(fraction) => {
            let kept = format!("{:0<3}", &fraction[..fraction_length.min(3)]);
            (digits(&kept)?, &fraction[fraction_length..])
        }
        None => (0, rest),
    };
    let offset_minutes = match zone {
        "Z" => 0,
        _ => {
            let sign = match zone.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            if zone.len() != 6 || zone.as_bytes()[3] != b':' {
                return None;
            }
            let (hours, minutes) = (digits(&zone[1..3])?, digits(&zone[4..6])?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            sign * (hours * 60 + minutes)
        }
    };
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        _ => return None,
    };
    if day < 1 || day > days_in_month || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some((((days_from_civil(year, month, day) * 24 + hour) * 60 + minute - offset_minutes) * 60 + second) * 1000 + millis)
}

#[cfg(test)]
mod tests {
    use super::parse_iso_utc_ms;

    #[test]
    fn parses_the_transcript_form_only() {
        assert_eq!(parse_iso_utc_ms("2024-02-29T23:59:59.999Z"), Some(1_709_251_199_999));
        assert_eq!(parse_iso_utc_ms("2000-01-01T00:00:00.000Z"), Some(946_684_800_000));
        assert_eq!(parse_iso_utc_ms("1969-12-31T23:59:59.000Z"), Some(-1000));
        assert_eq!(parse_iso_utc_ms("2026-12-03T00:09:59.632601+00:00"), Some(1_796_256_599_632));
        assert_eq!(parse_iso_utc_ms("2026-12-03T00:09:59.6+00:00"), Some(1_796_256_599_600));
        assert_eq!(parse_iso_utc_ms("2026-12-03T00:09:59.999999999Z"), Some(1_796_256_599_999));
        assert_eq!(parse_iso_utc_ms("2026-12-03T00:09:59+05:30"), Some(1_796_236_799_000));
        assert_eq!(parse_iso_utc_ms("2026-12-03T00:09:59-08:00"), Some(1_796_285_399_000));
        assert_eq!(parse_iso_utc_ms("2026-12-03T00:09:59+23:59"), Some(1_796_170_259_000));
        for other in [
            "",
            "2026-12-02T19:33:20",
            "2026-12-02T19:33:20.Z",
            "2026-12-02T19:33:20+00",
            "2026-12-02T19:33:20+24:00",
            "2026-12-02T19:33:20+00:60",
            "2026-12-02T19:33:20 +00:00",
            "2026-12-02T19:33:20*00:00",
            "2026-12-02T19:33:20+0a:00",
            "2026-13-02T19:33:20Z",
            "2026-02-30T19:33:20Z",
            "2026-12-02T24:00:00Z",
            "2026-12-02T19:60:00Z",
            "2026-12-02T19:33:60Z",
            "2023-02-29T00:00:00Z",
            "20x6-12-02T19:33:20Z",
            "2026-12-02T19:33:20.abcZ",
            "2026-12-02T19:33:20\u{e9}",
        ] {
            assert_eq!(parse_iso_utc_ms(other), None, "{other}");
        }
    }
}
