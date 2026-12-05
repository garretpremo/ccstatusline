//! The rate-limit usage a render shows: what the payload reports, refreshed
//! from the shared usage cache when the session has been idle.
//!
//! The original calls the usage API when its cache is stale. This port never
//! does: it declines instead, and the original, run in its place, refreshes
//! the cache for every later render.

use std::path::PathBuf;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::claude::config_dir;
use crate::env::Env;
use crate::settings::Settings;
use crate::status::Status;
use crate::transcript::time::parse_iso_utc_ms;
use crate::unsupported::{unsupported, Fast};

/// How long the usage cache is trusted, in seconds.
const CACHE_MAX_AGE_SECONDS: i64 = 180;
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Session,
    SessionReset,
    Weekly,
    WeeklyReset,
}

#[derive(Debug, Clone, Copy)]
struct Requirement {
    field: Field,
    /// Read the field from the cache even when the payload has it.
    from_api: bool,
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

    /// A cached answer supplies a reset time once it supplies the window's
    /// percent: the API sends no reset for a window nothing has used.
    fn supplies(&self, field: Field) -> bool {
        self.has(field)
            || match field {
                Field::SessionReset => self.session.is_some(),
                Field::WeeklyReset => self.weekly.is_some(),
                _ => false,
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
    Ok(Some(Usage { session, session_reset_ms, weekly, weekly_reset_ms, api_session: None }))
}

fn requirements(settings: &Settings) -> (Vec<Requirement>, bool) {
    let mut requirements = Vec::new();
    let mut reads_limit = false;
    let plain = |field| Requirement { field, from_api: false };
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
                requirements.push(plain(Field::SessionReset));
                reads_limit |= item.hides("under-limit");
            }
            _ => {}
        }
    }
    if reads_limit {
        requirements.push(Requirement { field: Field::Session, from_api: true });
    }
    (requirements, reads_limit)
}

pub(crate) fn fingerprint(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

/// Fingerprints of the current login, as the cache records them: of the
/// refresh token (preferred) and of the access token. `None` without a login.
fn login_fingerprints(env: &Env) -> Fast<Option<(String, String)>> {
    let Ok(text) = std::fs::read_to_string(config_dir(env)?.join(".credentials.json")) else {
        return Ok(None);
    };
    let Ok(credentials) = serde_json::from_str::<Value>(&text) else {
        return unsupported("credentials file this port cannot judge");
    };
    let Some(root) = credentials.as_object() else {
        return Ok(None);
    };
    let oauth = match root.get("claudeAiOauth") {
        Some(Value::Object(oauth)) => oauth,
        _ => return Ok(None),
    };
    let token = |key: &str| match oauth.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(token)) => Ok(Some(token.as_str())),
        Some(_) => Err(()),
    };
    let (Ok(access), Ok(refresh)) = (token("accessToken"), token("refreshToken")) else {
        return Ok(None);
    };
    let Some(access) = access.filter(|token| !token.is_empty()) else {
        return Ok(None);
    };
    let access_fingerprint = fingerprint(access);
    let preferred = refresh.filter(|token| !token.is_empty()).map_or_else(|| access_fingerprint.clone(), fingerprint);
    Ok(Some((preferred, access_fingerprint)))
}

/// A usage answer read from the cache, with when it was fetched.
struct Cached {
    usage: Usage,
    fetched_at_ms: f64,
}

fn cache_path(env: &Env) -> Fast<PathBuf> {
    let Some(directory) = config_dir(env)?.to_str().map(str::to_string) else {
        return unsupported("configuration directory is not UTF-8");
    };
    Ok(env.cache_dir().join(format!("usage-{}.json", fingerprint(&directory))))
}

/// Reads the usage cache when it is fresh, belongs to the current login and
/// has every needed field. Anything else declines: the original would go on to
/// the usage API.
fn read_cache(env: &Env, needed: &[Field]) -> Fast<Cached> {
    let stale = || unsupported("usage cache is stale or incomplete");
    let path = cache_path(env)?;
    let Ok(modified) = std::fs::metadata(&path).and_then(|metadata| metadata.modified()) else {
        return stale();
    };
    let Ok(since_epoch) = modified.duration_since(std::time::UNIX_EPOCH) else {
        return stale();
    };
    let age_seconds = env.now_ms.div_euclid(1000) - i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX);
    if age_seconds.abs() >= CACHE_MAX_AGE_SECONDS {
        return stale();
    }
    let Some(cache) = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()) else {
        return stale();
    };
    let Some(cache) = cache.as_object() else {
        return stale();
    };
    let number = |key: &str| match cache.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => Ok(number.as_f64()),
        Some(_) => Err(()),
    };
    let reset = |key: &str| match cache.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => parse_iso_utc_ms(text).map(Some).ok_or(()),
        Some(_) => Err(()),
    };
    let has_error = !matches!(cache.get("error"), None | Some(Value::Null));
    let (Ok(session), Ok(session_reset_ms), Ok(weekly), Ok(weekly_reset_ms)) =
        (number("sessionUsage"), reset("sessionResetAt"), number("weeklyUsage"), reset("weeklyResetAt"))
    else {
        return stale();
    };
    // The other fields the cache holds belong to widgets this port lacks; their shape must still be valid.
    let others_valid = cache.iter().all(|(key, value)| match key.as_str() {
        "weeklySonnetUsage" | "weeklyOpusUsage" | "fableUsage" | "extraUsageLimit" | "extraUsageUsed" | "extraUsageUtilization" => {
            value.is_number() || value.is_null()
        }
        "weeklySonnetResetAt" | "weeklyOpusResetAt" | "fableResetAt" | "extraUsageCurrency" => value.is_string() || value.is_null(),
        "extraUsageEnabled" => value.is_boolean() || value.is_null(),
        _ => true,
    });
    let usage = Usage { session, session_reset_ms, weekly, weekly_reset_ms, api_session: None };
    if has_error || !others_valid || !needed.iter().all(|field| usage.supplies(*field)) {
        return stale();
    }
    if let Some((preferred, access)) = login_fingerprints(env)? {
        let cached = cache.get("tokenHash").and_then(Value::as_str);
        if cached != Some(preferred.as_str()) && cached != Some(access.as_str()) {
            return stale();
        }
    }
    Ok(Cached { usage, fetched_at_ms: since_epoch.as_secs_f64() * 1000.0 })
}

/// Replaces an idle session's payload percent with the cache's, for a window
/// the cache saw later: the same window and no lower, or a newer window.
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
    let idle_since = last_response_ms.filter(|seen| !payload_fields.is_empty() && env.now_ms - seen > PAYLOAD_TRUSTED_MS);
    if idle_since.is_some() {
        requirements.extend(payload_fields.iter().map(|field| Requirement { field: *field, from_api: true }));
    }
    let mut missing: Vec<Field> = Vec::new();
    for requirement in &requirements {
        let satisfied = payload.is_some_and(|payload| payload.has(requirement.field));
        if (requirement.from_api || !satisfied) && !missing.contains(&requirement.field) {
            missing.push(requirement.field);
        }
    }
    if missing.is_empty() {
        return Ok(payload);
    }

    let cached = read_cache(env, &missing)?;
    let api = cached.usage;
    let base = payload.unwrap_or_default();
    let mut usage = Usage {
        session: base.session.or(api.session),
        session_reset_ms: base.session_reset_ms.or(api.session_reset_ms),
        weekly: base.weekly.or(api.weekly),
        weekly_reset_ms: base.weekly_reset_ms.or(api.weekly_reset_ms),
        api_session: None,
    };
    if let (Some(seen), Some(payload)) = (idle_since, payload) {
        if cached.fetched_at_ms > seen as f64 {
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
    let api_block_is_current = api.session_reset_ms.is_none_or(|reset| reset > env.now_ms);
    if reads_limit && api.session.is_some() && api_block_is_current {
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
