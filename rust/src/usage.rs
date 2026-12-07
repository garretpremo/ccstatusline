//! The rate-limit usage a render shows: what the payload reports, filled in
//! and, for a session left idle, refreshed from the usage API.

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::env::Env;
use crate::settings::Settings;
use crate::status::Status;
use crate::unsupported::{unsupported, Fast};
use crate::usage_fetch::{fetch, Answer, UsageError};

/// How long a payload's percentages stand without checking the cache.
const PAYLOAD_TRUSTED_MS: i64 = 3 * 60 * 1000;
/// Reset times this close together belong to the same window.
const SAME_WINDOW_MS: f64 = 60_000.0;

/// Usage of the 5-hour and weekly windows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    /// Percent of the 5-hour window used.
    pub session: Option<f64>,
    /// When the 5-hour window resets, in ms since the epoch.
    pub session_reset_ms: Option<i64>,
    /// Percent of the weekly window used.
    pub weekly: Option<f64>,
    /// When the weekly window resets.
    pub weekly_reset_ms: Option<i64>,
    /// The usage API's own 5-hour percent, kept for the at-limit hide states.
    pub api_session: Option<f64>,
    /// Why fields the widgets asked for are missing.
    pub error: Option<UsageError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Session,
    SessionReset,
    Weekly,
    WeeklyReset,
}

impl Field {
    /// The field's name in a usage answer.
    fn name(self) -> &'static str {
        match self {
            Field::Session => "sessionUsage",
            Field::SessionReset => "sessionResetAt",
            Field::Weekly => "weeklyUsage",
            Field::WeeklyReset => "weeklyResetAt",
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Requirement {
    field: Field,
    /// Ask the usage API for the field even when the payload has it.
    from_api: bool,
    /// A fetch made only for this is not an error for the rest of the line when it fails.
    suppresses_error: bool,
}

impl Usage {
    fn has(&self, field: Field) -> bool {
        match field {
            Field::Session => self.session.is_some(),
            Field::SessionReset => self.session_reset_ms.is_some(),
            Field::Weekly => self.weekly.is_some(),
            Field::WeeklyReset => self.weekly_reset_ms.is_some(),
        }
    }
}

/// A `rate_limits` period: percent used and reset time.
fn period(status: &Status, key: &str) -> Fast<(Option<f64>, Option<i64>)> {
    let Some(period) = status.section("rate_limits").and_then(|limits| limits.get(key)).and_then(Value::as_object) else {
        return Ok((None, None));
    };
    let used = period.get("used_percentage").and_then(Value::as_f64);
    let reset = match period.get("resets_at").and_then(Value::as_f64).filter(|seconds| seconds.is_finite()) {
        Some(seconds) if (seconds * 1000.0).abs() <= 8.64e15 => Some((seconds * 1000.0).trunc() as i64),
        Some(_) => return unsupported("rate limit reset time out of range"),
        None => None,
    };
    Ok((used, reset))
}

fn from_payload(status: &Status) -> Fast<Option<Usage>> {
    if status.section("rate_limits").is_none() {
        return Ok(None);
    }
    for unported in ["seven_day_sonnet", "seven_day_opus"] {
        // Read only by widgets this port lacks, but the original converts their reset times too.
        period(status, unported)?;
    }
    let (session, session_reset_ms) = period(status, "five_hour")?;
    let (weekly, weekly_reset_ms) = period(status, "seven_day")?;
    Ok(Some(Usage { session, session_reset_ms, weekly, weekly_reset_ms, ..Usage::default() }))
}

fn requirements(settings: &Settings) -> (Vec<Requirement>, bool) {
    let mut requirements = Vec::new();
    let mut reads_limit = false;
    let plain = |field| Requirement { field, from_api: false, suppresses_error: false };
    for item in settings.lines.iter().flatten() {
        match item.kind.as_str() {
            "session-usage" => {
                requirements.push(plain(Field::Session));
                if item.flag("cursor") {
                    requirements.push(plain(Field::SessionReset));
                }
                reads_limit |= item.hides("at-limit");
            }
            "weekly-usage" => {
                requirements.push(plain(Field::Weekly));
                if item.flag("cursor") {
                    requirements.push(plain(Field::WeeklyReset));
                }
            }
            "reset-timer" => {
                requirements.push(Requirement { suppresses_error: true, ..plain(Field::SessionReset) });
                reads_limit |= item.hides("under-limit");
            }
            _ => {}
        }
    }
    if reads_limit {
        requirements.push(Requirement { field: Field::Session, from_api: true, suppresses_error: true });
    }
    (requirements, reads_limit)
}

pub(crate) fn fingerprint(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

/// Replaces an idle session's payload percent with the usage API's, for a window
/// the API reported on later: the same window and no lower, or a newer window.
fn refresh_window(payload: (Option<f64>, Option<i64>), api: (Option<f64>, Option<i64>), now_ms: i64) -> Option<(f64, Option<i64>)> {
    let (payload_percent, api_percent) = (payload.0?, api.0?);
    let as_number = |reset: Option<i64>| reset.map_or(f64::NAN, |reset| reset as f64);
    let (payload_reset, api_reset) = (as_number(payload.1), as_number(api.1));
    let is_same_window = (payload_reset - api_reset).abs() <= SAME_WINDOW_MS;
    let api_window_is_current = api_reset.is_nan() || api_reset > now_ms as f64;
    let payload_window_is_over = payload_reset <= now_ms as f64 && api_window_is_current;
    let replace = if is_same_window { api_percent >= payload_percent } else { payload_window_is_over };
    replace.then_some((api_percent, api.1))
}

/// The 5-hour and weekly figures of a usage answer.
fn from_answer(answer: &Answer) -> Usage {
    Usage {
        session: answer.number(Field::Session.name()),
        session_reset_ms: answer.reset_ms(Field::SessionReset.name()),
        weekly: answer.number(Field::Weekly.name()),
        weekly_reset_ms: answer.reset_ms(Field::WeeklyReset.name()),
        ..Usage::default()
    }
}

/// Works out the usage the widgets show. `None` when no widget needs it or
/// nothing is known. `last_response_ms` is when the session last got a response.
pub fn resolve(status: &Status, settings: &Settings, env: &Env, last_response_ms: Option<i64>) -> Fast<Option<Usage>> {
    if !cfg!(target_os = "linux") {
        return unsupported("usage on this platform");
    }
    let (mut requirements, reads_limit) = requirements(settings);
    if requirements.is_empty() {
        return Ok(None);
    }
    let payload = from_payload(status)?;
    let payload_fields: Vec<Field> = [Field::Session, Field::Weekly]
        .into_iter()
        .filter(|field| payload.is_some_and(|payload| payload.has(*field)) && requirements.iter().any(|requirement| requirement.field == *field))
        .collect();
    // A session left idle keeps the percents of its last response while other
    // sessions use the limits up, so past a few minutes the API is asked too.
    let idle_since = last_response_ms.filter(|seen| !payload_fields.is_empty() && env.now_ms - seen > PAYLOAD_TRUSTED_MS);
    if idle_since.is_some() {
        requirements.extend(payload_fields.iter().map(|field| Requirement { field: *field, from_api: true, suppresses_error: true }));
    }
    let mut missing: Vec<Field> = Vec::new();
    let mut suppresses_error = true;
    for requirement in &requirements {
        if requirement.from_api || !payload.is_some_and(|payload| payload.has(requirement.field)) {
            if !missing.contains(&requirement.field) {
                missing.push(requirement.field);
            }
            suppresses_error &= requirement.suppresses_error;
        }
    }
    if missing.is_empty() {
        return Ok(payload);
    }

    let wanted: Vec<&str> = missing.iter().map(|field| field.name()).collect();
    let answer = fetch(env, &wanted)?;
    let api = from_answer(&answer);
    let base = payload.unwrap_or_default();
    let mut usage = Usage {
        session: base.session.or(api.session),
        session_reset_ms: base.session_reset_ms.or(api.session_reset_ms),
        weekly: base.weekly.or(api.weekly),
        weekly_reset_ms: base.weekly_reset_ms.or(api.weekly_reset_ms),
        ..Usage::default()
    };
    if answer.error.is_some() && suppresses_error {
        // The fetch was made only for fields that can do without: its failure is not shown.
        return Ok(if answer.has_any() { Some(usage) } else { payload });
    }
    usage.error = answer.error;
    if let (Some(seen), Some(payload), None) = (idle_since, payload, answer.error) {
        if answer.fetched_at_ms.is_some_and(|fetched_at| fetched_at > seen as f64) {
            if let Some((percent, reset)) = refresh_window((payload.session, payload.session_reset_ms), (api.session, api.session_reset_ms), env.now_ms) {
                usage.session = Some(percent);
                usage.session_reset_ms = reset;
            }
            if let Some((percent, reset)) = refresh_window((payload.weekly, payload.weekly_reset_ms), (api.weekly, api.weekly_reset_ms), env.now_ms) {
                usage.weekly = Some(percent);
                usage.weekly_reset_ms = reset;
            }
        }
    }
    // A cached answer can outlive its block, and a stale one says nothing new.
    let api_block_is_current = api.session_reset_ms.is_none_or(|reset| reset > env.now_ms);
    if reads_limit && api.session.is_some() && api_block_is_current && !answer.is_stale_fallback {
        usage.api_session = api.session;
    }
    Ok(Some(usage))
}

/// Whether the 5-hour window is used up, by the usage API's percent when one
/// was read, else the payload's.
pub fn is_at_session_limit(usage: Option<&Usage>, status: &Status) -> bool {
    let from_payload =
        || status.section("rate_limits").and_then(|limits| limits.get("five_hour")).and_then(|period| period.get("used_percentage")).and_then(Value::as_f64);
    usage.and_then(|usage| usage.api_session).or_else(from_payload).is_some_and(|percent| percent >= 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_refresh_rules() {
        let now = 1_000_000;
        // Same window: the cache wins only when it is no lower.
        assert_eq!(refresh_window((Some(20.0), Some(now + 5000)), (Some(25.0), Some(now + 5400)), now), Some((25.0, Some(now + 5400))));
        assert_eq!(refresh_window((Some(20.0), Some(now + 5000)), (Some(10.0), Some(now + 5400)), now), None);
        // Different window: only once the payload's has ended and the cache's is current.
        assert_eq!(refresh_window((Some(90.0), Some(now - 1)), (Some(3.0), Some(now + 900_000)), now), Some((3.0, Some(now + 900_000))));
        assert_eq!(refresh_window((Some(90.0), Some(now - 1)), (Some(3.0), None), now), Some((3.0, None)));
        assert_eq!(refresh_window((Some(90.0), Some(now + 400_000)), (Some(3.0), Some(now + 900_000)), now), None);
        assert_eq!(refresh_window((Some(90.0), Some(now - 500_000)), (Some(3.0), Some(now - 100_000)), now), None);
        assert_eq!(refresh_window((Some(90.0), None), (Some(3.0), Some(now + 9)), now), None);
        assert_eq!(refresh_window((None, None), (Some(3.0), None), now), None);
    }

    #[test]
    fn fingerprints_are_truncated_sha256() {
        assert_eq!(fingerprint(""), "e3b0c44298fc1c14");
        assert_eq!(fingerprint("abc"), "ba7816bf8f01cfea");
    }
}
