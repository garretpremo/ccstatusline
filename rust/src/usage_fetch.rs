//! Usage from Anthropic's usage API, fetched and cached the way the original
//! does it: a per-profile cache file reused for three minutes, a lock file
//! that spaces out attempts and carries rate-limit backoffs, a short backoff
//! after finding no login, and the last good answer served while the API
//! cannot be reached.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};
use ureq::tls::{parse_pem, Certificate, PemItem, RootCerts, TlsConfig};

use crate::claude::{config_dir, resolved_config_dir};
use crate::env::Env;
use crate::jsnum::parse_int;
use crate::json::{stringify, Object};
use crate::jstext::trim;
use crate::transcript::time::parse_iso_utc_ms;
use crate::unsupported::{unsupported, Fast};
use crate::usage::fingerprint;

/// How long a cached answer is reused, in seconds.
const CACHE_MAX_AGE: i64 = 180;
/// How long one attempt keeps others from the API, in seconds.
const LOCK_MAX_AGE: i64 = 30;
/// Backoff after a rate limit that names none, in seconds.
const DEFAULT_RATE_LIMIT_BACKOFF: f64 = 300.0;
/// The furthest ahead a lock may block: a day.
const MAX_LOCK_HORIZON: f64 = 86_400.0;
const API_HOST: &str = "api.anthropic.com";
const API_TIMEOUT: Duration = Duration::from_secs(5);
/// More than any answer holds; a body past it fails the request.
const MAX_BODY_BYTES: u64 = 64 * 1024 * 1024;

/// Why usage could not be fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsageError {
    /// No OAuth login was found.
    NoCredentials,
    /// Another attempt holds the lock.
    Timeout,
    /// The API asked to back off.
    RateLimited,
    /// The request failed.
    ApiError,
    /// The answer made no sense.
    ParseError,
}

impl UsageError {
    const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::NoCredentials, "no-credentials", "[No credentials]"),
        (Self::Timeout, "timeout", "[Timeout]"),
        (Self::RateLimited, "rate-limited", "[Rate limited]"),
        (Self::ApiError, "api-error", "[API Error]"),
        (Self::ParseError, "parse-error", "[Parse Error]"),
    ];

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|entry| entry.1 == name).map(|entry| entry.0)
    }

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|entry| entry.0 == self).map_or("", |entry| entry.1)
    }

    /// What a widget shows in place of the missing figure.
    pub fn message(self) -> &'static str {
        Self::ALL.iter().find(|entry| entry.0 == self).map_or("", |entry| entry.2)
    }
}

/// How a cached field is typed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    Text,
    Flag,
}

/// The fields of a usage answer, in the order the original writes them.
const FIELDS: [(&str, Kind); 15] = [
    ("sessionUsage", Kind::Number),
    ("sessionResetAt", Kind::Text),
    ("weeklyUsage", Kind::Number),
    ("weeklyResetAt", Kind::Text),
    ("extraUsageEnabled", Kind::Flag),
    ("extraUsageLimit", Kind::Number),
    ("extraUsageUsed", Kind::Number),
    ("extraUsageUtilization", Kind::Number),
    ("extraUsageCurrency", Kind::Text),
    ("weeklySonnetUsage", Kind::Number),
    ("weeklySonnetResetAt", Kind::Text),
    ("weeklyOpusUsage", Kind::Number),
    ("weeklyOpusResetAt", Kind::Text),
    ("fableUsage", Kind::Number),
    ("fableResetAt", Kind::Text),
];

/// Each window's reset field with the percent parsed from the same API
/// bucket: once the percent is known, a missing reset time is conclusive.
const WINDOWS: [(&str, &str); 5] = [
    ("sessionResetAt", "sessionUsage"),
    ("weeklyResetAt", "weeklyUsage"),
    ("weeklySonnetResetAt", "weeklySonnetUsage"),
    ("weeklyOpusResetAt", "weeklyOpusUsage"),
    ("fableResetAt", "fableUsage"),
];
const EXTRA_USAGE_DETAILS: [&str; 3] = ["extraUsageLimit", "extraUsageUsed", "extraUsageUtilization"];
const FABLE_FIELDS: [&str; 2] = ["fableUsage", "fableResetAt"];
/// Per-model weekly windows: the name the API scopes a limit by, its older
/// flat bucket, and the fields it fills.
const MODEL_BUCKETS: [(&str, Option<&str>, &str, &str); 3] = [
    ("sonnet", Some("seven_day_sonnet"), "weeklySonnetUsage", "weeklySonnetResetAt"),
    ("opus", Some("seven_day_opus"), "weeklyOpusUsage", "weeklyOpusResetAt"),
    ("fable", None, "fableUsage", "fableResetAt"),
];

/// A usage answer: the fields that are set, as they arrived, and what went
/// wrong getting the rest.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    fields: Object,
    /// Why some or all fields are missing.
    pub error: Option<UsageError>,
    /// When the usage API sent these values, in milliseconds.
    pub fetched_at_ms: Option<f64>,
    /// The last good cache, served past its lifetime because the API cannot be reached.
    pub is_stale_fallback: bool,
}

impl Answer {
    fn failed(error: UsageError) -> Self {
        Self { error: Some(error), ..Self::default() }
    }

    /// A numeric field.
    pub fn number(&self, field: &str) -> Option<f64> {
        self.fields.get(field).and_then(Value::as_f64)
    }

    /// A reset time, in milliseconds since the epoch; `None` when unset or not a date.
    pub fn reset_ms(&self, field: &str) -> Option<i64> {
        self.fields.get(field).and_then(Value::as_str).and_then(parse_iso_utc_ms)
    }

    /// Whether any field is set.
    pub fn has_any(&self) -> bool {
        !self.fields.is_empty()
    }

    fn has(&self, field: &str) -> bool {
        self.fields.contains_key(field)
    }

    /// Whether the answer settles a field: it holds it, or holds what shows
    /// the API has no such value to give.
    fn settles(&self, field: &str) -> bool {
        self.has(field)
            || WINDOWS.iter().any(|(reset, percent)| *reset == field && self.has(percent))
            || (self.has("extraUsageEnabled") && EXTRA_USAGE_DETAILS.contains(&field))
            || ((self.has("sessionUsage") || self.has("weeklyUsage")) && FABLE_FIELDS.contains(&field))
    }

    fn settles_all(&self, fields: &[&str]) -> bool {
        fields.iter().all(|field| self.settles(field))
    }

    fn set(&mut self, field: &str, value: Option<Value>) {
        if let Some(value) = value {
            self.fields.insert(field.to_string(), value);
        }
    }

    /// Forgets each window whose reset time has passed.
    fn without_reset_windows(mut self, now: i64) -> Self {
        for (reset, percent) in WINDOWS {
            if self.reset_ms(reset).is_some_and(|reset_ms| reset_ms <= now * 1000) {
                self.fields.shift_remove(reset);
                self.fields.shift_remove(percent);
            }
        }
        self
    }
}

/// A cache file's contents: the answer, and the login it belongs to. `None`
/// for anything the original's schema rejects.
fn parse_cache(raw: &str) -> Option<(Answer, Option<String>)> {
    let cache = serde_json::from_str::<Value>(raw).ok()?;
    let cache = cache.as_object()?;
    let mut answer = Answer::default();
    for (field, kind) in FIELDS {
        let value = match (cache.get(field), kind) {
            (None | Some(Value::Null), _) => continue,
            (Some(value @ Value::Number(_)), Kind::Number) | (Some(value @ Value::String(_)), Kind::Text) | (Some(value @ Value::Bool(_)), Kind::Flag) => value,
            _ => return None,
        };
        answer.fields.insert(field.to_string(), value.clone());
    }
    answer.error = match cache.get("error") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => UsageError::from_name(name),
        Some(_) => return None,
    };
    let token_hash = cache.get("tokenHash").and_then(Value::as_str).map(str::to_string);
    Some((answer, token_hash))
}

/// An optional field of an API object that must be of one type when set:
/// `Err` for any other type, which fails the whole answer.
fn typed<'a>(object: &'a Object, key: &str, accepts: fn(&Value) -> bool) -> Result<Option<&'a Value>, ()> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) if accepts(value) => Ok(Some(value)),
        Some(_) => Err(()),
    }
}

/// A usage bucket: `Ok(None)` when absent, `Ok(Some(None))` when null.
type Bucket<'a> = Option<Option<&'a Object>>;

fn bucket<'a>(response: &'a Object, key: &str) -> Result<Bucket<'a>, ()> {
    match response.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::Object(bucket)) => {
            typed(bucket, "utilization", Value::is_number)?;
            typed(bucket, "resets_at", Value::is_string)?;
            Ok(Some(Some(bucket)))
        }
        Some(_) => Err(()),
    }
}

/// A null bucket (an account without that window) reads as nothing used.
fn bucket_percent(bucket: Bucket<'_>) -> Option<Value> {
    match bucket {
        None => None,
        Some(None) => Some(json!(0)),
        Some(Some(bucket)) => bucket.get("utilization").filter(|value| value.is_number()).cloned(),
    }
}

fn bucket_reset(bucket: Bucket<'_>) -> Option<Value> {
    bucket.flatten().and_then(|bucket| bucket.get("resets_at")).filter(|value| value.is_string()).cloned()
}

/// One entry of the newer `limits` list.
struct Limit<'a> {
    kind: Option<&'a str>,
    percent: Option<&'a Value>,
    resets_at: Option<&'a Value>,
    model: Option<&'a str>,
}

impl Limit<'_> {
    /// Nothing used and no reset time is not a real window, unless the entry
    /// names a model: a per-model quota reads so until the model is first used.
    fn is_placeholder(&self) -> bool {
        self.model.is_none_or(str::is_empty) && self.percent.and_then(Value::as_f64).unwrap_or(0.0) == 0.0 && self.resets_at.is_none()
    }

    fn percent(&self) -> Option<Value> {
        self.percent.filter(|_| !self.is_placeholder()).cloned()
    }

    fn reset(&self) -> Option<Value> {
        self.resets_at.filter(|_| !self.is_placeholder()).cloned()
    }
}

fn limits(response: &Object) -> Result<Vec<Limit<'_>>, ()> {
    let entries = match response.get("limits") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(()),
    };
    entries
        .iter()
        .map(|entry| {
            let entry = entry.as_object().ok_or(())?;
            // A scope of the wrong shape reads as no scope; a model of the wrong shape likewise.
            let model = entry.get("scope").and_then(Value::as_object).and_then(|scope| match scope.get("model") {
                Some(Value::Object(model)) => match model.get("display_name") {
                    None | Some(Value::Null) => Some(None),
                    Some(Value::String(name)) => Some(Some(name.as_str())),
                    Some(_) => None,
                },
                None | Some(Value::Null) => Some(None),
                Some(_) => None,
            });
            Ok(Limit {
                kind: typed(entry, "kind", Value::is_string)?.and_then(Value::as_str),
                percent: typed(entry, "percent", Value::is_number)?,
                resets_at: typed(entry, "resets_at", Value::is_string)?,
                model: model.flatten(),
            })
        })
        .collect()
}

/// Reads the usage API's answer. The flat buckets come first; an account
/// moved to the `limits` list fills each missing field from there.
fn parse_response(raw: &str) -> Option<Answer> {
    let response = serde_json::from_str::<Value>(raw).ok()?;
    let response = response.as_object()?;
    let parsed = (|| -> Result<Answer, ()> {
        let limits = limits(response)?;
        let limit = |kind: &str| limits.iter().find(|limit| limit.kind == Some(kind));
        let (five_hour, seven_day) = (bucket(response, "five_hour")?, bucket(response, "seven_day")?);
        let mut answer = Answer::default();
        answer.set("sessionUsage", bucket_percent(five_hour).or_else(|| limit("session").and_then(Limit::percent)));
        answer.set("sessionResetAt", bucket_reset(five_hour).or_else(|| limit("session").and_then(Limit::reset)));
        answer.set("weeklyUsage", bucket_percent(seven_day).or_else(|| limit("weekly_all").and_then(Limit::percent)));
        answer.set("weeklyResetAt", bucket_reset(seven_day).or_else(|| limit("weekly_all").and_then(Limit::reset)));
        match response.get("extra_usage") {
            None | Some(Value::Null) => {}
            Some(Value::Object(extra)) => {
                answer.set("extraUsageEnabled", typed(extra, "is_enabled", Value::is_boolean)?.cloned());
                answer.set("extraUsageLimit", typed(extra, "monthly_limit", Value::is_number)?.cloned());
                answer.set("extraUsageUsed", typed(extra, "used_credits", Value::is_number)?.cloned());
                answer.set("extraUsageUtilization", typed(extra, "utilization", Value::is_number)?.cloned());
                answer.set("extraUsageCurrency", typed(extra, "currency", Value::is_string)?.cloned());
            }
            Some(_) => return Err(()),
        }
        for (model, legacy_key, percent_field, reset_field) in MODEL_BUCKETS {
            // The schema checks the two older per-model buckets whether or not they are used.
            let legacy = match legacy_key {
                Some(key) => bucket(response, key)?,
                None => None,
            };
            let scoped = limits.iter().find(|limit| limit.kind == Some("weekly_scoped") && limit.model.unwrap_or("").to_lowercase().contains(model));
            answer.set(percent_field, scoped.and_then(Limit::percent).or_else(|| bucket_percent(legacy)));
            answer.set(reset_field, scoped.and_then(Limit::reset).or_else(|| bucket_reset(legacy)));
        }
        Ok(answer)
    })();
    parsed.ok()
}

/// An OAuth login: the token the API is called with, and the one that names the account.
struct Credentials {
    access: String,
    refresh: Option<String>,
}

impl Credentials {
    /// The fingerprints a cache may carry for this login: of the refresh
    /// token, which survives access-token rotation, and of the access token.
    fn fingerprints(&self) -> (String, String) {
        let access = fingerprint(&self.access);
        (self.refresh.as_deref().filter(|token| !token.is_empty()).map_or_else(|| access.clone(), fingerprint), access)
    }
}

fn read_credentials(env: &Env) -> Fast<Option<Credentials>> {
    let Ok(bytes) = std::fs::read(config_dir(env)?.join(".credentials.json")) else {
        return Ok(None);
    };
    let Ok(credentials) = serde_json::from_slice::<Value>(&bytes) else {
        return unsupported("credentials file this port cannot judge");
    };
    let oauth = match credentials.as_object().and_then(|root| root.get("claudeAiOauth")) {
        Some(Value::Object(oauth)) => oauth,
        _ => return Ok(None),
    };
    let token = |key: &str| match oauth.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(token)) => Ok(Some(token.clone())),
        Some(_) => Err(()),
    };
    let (Ok(access), Ok(refresh)) = (token("accessToken"), token("refreshToken")) else {
        return Ok(None);
    };
    Ok(access.filter(|token| !token.is_empty()).map(|access| Credentials { access, refresh }))
}

/// Where a proxied request goes first.
struct ProxyAddress {
    host: String,
    port: u16,
}

/// Whether `NO_PROXY` or `no_proxy` keeps requests to the API off the proxy:
/// `*`, the host, or a domain it is in, each optionally with `:443`.
fn is_excluded_from_proxy(env: &Env) -> bool {
    ["NO_PROXY", "no_proxy"]
        .iter()
        .filter_map(|name| env.vars.get(*name))
        .flat_map(|value| value.split(|character: char| character == ',' || character.is_ascii_whitespace()))
        .any(|entry| {
            let entry = entry.to_lowercase();
            let entry = match entry.rsplit_once(':') {
                Some((host, "443")) => host,
                Some(_) => return false,
                None => entry.as_str(),
            };
            let domain = entry.strip_prefix("*.").or_else(|| entry.strip_prefix('.')).unwrap_or(entry);
            entry == "*" || (!domain.is_empty() && (API_HOST == domain || API_HOST.ends_with(&format!(".{domain}"))))
        })
}

/// The proxy `HTTPS_PROXY` names, when it is a plain HTTP proxy given as
/// `[http://]host[:port]`. Anything else declines: the original hands the
/// value to a URL parser this port does not have.
fn proxy_address(env: &Env) -> Fast<Option<ProxyAddress>> {
    let Some(raw) = env.vars.get("HTTPS_PROXY") else {
        return Ok(None);
    };
    let value = trim(raw);
    if value.is_empty() || is_excluded_from_proxy(env) {
        return Ok(None);
    }
    let address = value.strip_prefix("http://").unwrap_or(value);
    let address = address.strip_suffix('/').unwrap_or(address);
    let (host, port) = address.rsplit_once(':').map_or((address, "80"), |(host, port)| (host, port));
    let is_plain_host = !host.is_empty() && host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-');
    match port.parse::<u16>() {
        // Written plainly: no sign, no leading zero.
        Ok(number) if is_plain_host && number > 0 && number.to_string() == port => Ok(Some(ProxyAddress { host: host.to_string(), port: number })),
        _ => unsupported("proxy URL needs full URL parsing"),
    }
}

/// Settings that change how Node reaches the API in ways this port does not follow.
fn check_node_environment(env: &Env) -> Fast<()> {
    for name in ["NODE_OPTIONS", "NODE_USE_ENV_PROXY", "NODE_USE_SYSTEM_CA"] {
        if env.var(name).is_some() {
            return unsupported(format!("usage fetch under {name}"));
        }
    }
    Ok(())
}

enum Fetched {
    Body(String),
    RateLimited(f64),
    Failed,
}

/// Seconds a `Retry-After` header asks for: a whole number, or a date.
fn retry_after_seconds(header: Option<&str>, now_ms: i64) -> Option<f64> {
    let value = trim(header?);
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse::<f64>().ok().filter(|seconds| *seconds > 0.0);
    }
    let retry_at = parse_iso_utc_ms(value).or_else(|| parse_http_date_ms(value))?;
    let seconds = ((retry_at - now_ms) as f64 / 1000.0).ceil();
    (seconds > 0.0).then_some(seconds)
}

/// An HTTP date such as `Wed, 21 Oct 2026 07:28:00 GMT`.
fn parse_http_date_ms(text: &str) -> Option<i64> {
    let mut parts = text.split_ascii_whitespace();
    let (_weekday, day, month, year, time, zone) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let month =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|name| name.eq_ignore_ascii_case(month))? + 1;
    if parts.next().is_some() || !matches!(zone, "GMT" | "UTC") || day.len() > 2 || year.len() != 4 || time.len() != 8 {
        return None;
    }
    parse_iso_utc_ms(&format!("{year}-{month:02}-{:02}T{time}Z", parse_int(day).filter(|day| (1..=31).contains(day))?))
}

/// Whom to trust, as Node decides it: the Mozilla roots, plus the
/// certificates in the file `NODE_EXTRA_CA_CERTS` names when it can be read,
/// and anyone at all under `NODE_TLS_REJECT_UNAUTHORIZED=0`.
fn tls_config(env: &Env) -> TlsConfig {
    let mut config = TlsConfig::builder().disable_verification(env.var("NODE_TLS_REJECT_UNAUTHORIZED") == Some("0"));
    let extra: Vec<Certificate<'static>> = env
        .var("NODE_EXTRA_CA_CERTS")
        .and_then(|path| std::fs::read(path).ok())
        .map(|pem| parse_pem(&pem).filter_map(|item| if let Ok(PemItem::Certificate(certificate)) = item { Some(certificate) } else { None }).collect())
        .unwrap_or_default();
    if !extra.is_empty() {
        let shipped = webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|root| Certificate::from_der(root.as_ref()).to_owned());
        config = config.root_certs(RootCerts::new_with_certs(&shipped.chain(extra).collect::<Vec<_>>()));
    }
    config.build()
}

/// Asks the usage API, giving up after five seconds.
fn fetch_from_api(token: &str, proxy: Option<&ProxyAddress>, env: &Env) -> Fetched {
    // Node's own agent keeps connections alive; the agent it uses through a proxy does not.
    let connection = if proxy.is_some() { "close" } else { "keep-alive" };
    let proxy =
        proxy.and_then(|address| ureq::Proxy::builder(ureq::ProxyProtocol::Http).host(&address.host).port(address.port).resolve_target(false).build().ok());
    let none = ureq::config::AutoHeaderValue::None;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls_config(env))
        .proxy(proxy)
        .timeout_global(Some(API_TIMEOUT))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .user_agent(none.clone())
        .accept(none.clone())
        .accept_encoding(none)
        .build()
        .into();
    let request = agent
        .get(format!("https://{API_HOST}/api/oauth/usage"))
        .header("Authorization", format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .header("Connection", connection);
    let Ok(mut response) = request.call() else {
        return Fetched::Failed;
    };
    let status = response.status().as_u16();
    let retry_after = response.headers().get("retry-after").and_then(|value| value.to_str().ok()).map(str::to_string);
    let Ok(bytes) = response.body_mut().with_config().limit(MAX_BODY_BYTES).read_to_vec() else {
        return Fetched::Failed;
    };
    match status {
        200 if !bytes.is_empty() => Fetched::Body(String::from_utf8_lossy(&bytes).into_owned()),
        429 => Fetched::RateLimited(retry_after_seconds(retry_after.as_deref(), env.clock_ms()).unwrap_or(DEFAULT_RATE_LIMIT_BACKOFF)),
        _ => Fetched::Failed,
    }
}

/// The three files a profile's usage state lives in.
struct Files {
    cache: PathBuf,
    lock: PathBuf,
    credentials_lock: PathBuf,
}

/// A file's modification time in milliseconds, as Node's `mtimeMs`.
fn modified_ms(path: &Path) -> Option<f64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0)
}

fn write_file(path: &Path, contents: &str) {
    // Best effort, as in the original: a failed write only costs a later attempt.
    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(path, contents));
}

fn write_lock(files: &Files, blocked_until: f64, error: UsageError) -> String {
    let contents = stringify(&json!({"blockedUntil": blocked_until, "error": error.name()}));
    write_file(&files.lock, &contents);
    contents
}

/// The lock in force: until when, and what it reports. A lock file that is
/// not the JSON form counts by its age, as the first versions wrote it.
fn active_lock(files: &Files, now: i64) -> Option<(f64, UsageError)> {
    let parsed = std::fs::read_to_string(&files.lock).ok().and_then(|raw| serde_json::from_str::<Value>(&raw).ok()).and_then(|lock| {
        let lock = lock.as_object()?;
        let blocked_until = lock.get("blockedUntil").filter(|value| value.is_number()).and_then(Value::as_f64)?;
        let error = match lock.get("error") {
            None => UsageError::Timeout,
            Some(Value::String(name)) => {
                UsageError::from_name(name).filter(|error| matches!(error, UsageError::Timeout | UsageError::RateLimited | UsageError::ParseError))?
            }
            Some(_) => return None,
        };
        Some((blocked_until, error))
    });
    if let Some((blocked_until, error)) = parsed {
        return (blocked_until > now as f64 && blocked_until <= now as f64 + MAX_LOCK_HORIZON).then_some((blocked_until, error));
    }
    let blocked_until = (modified_ms(&files.lock)? / 1000.0).floor() + LOCK_MAX_AGE as f64;
    (blocked_until > now as f64).then_some((blocked_until, UsageError::Timeout))
}

/// What the original calls the source of a profile's credentials, which a
/// "no login" backoff must match to apply.
fn credentials_source(env: &Env) -> Fast<String> {
    let raw = env.vars.get("CLAUDE_SECURESTORAGE_CONFIG_DIR").or_else(|| env.vars.get("CLAUDE_CONFIG_DIR")).map_or("", String::as_str);
    if !raw.is_ascii() {
        // The original normalizes the value's Unicode form before hashing it.
        return unsupported("configuration directory name needs normalising");
    }
    let service = if raw.is_empty() {
        Value::Null
    } else {
        use sha2::{Digest, Sha256};
        let suffix: String = Sha256::digest(raw.as_bytes()).iter().take(4).map(|byte| format!("{byte:02x}")).collect();
        json!(format!("Claude Code-credentials-{suffix}"))
    };
    let Some(directory) = config_dir(env)?.to_str().map(str::to_string) else {
        return unsupported("configuration directory is not UTF-8");
    };
    Ok(stringify(&json!([service, directory])))
}

/// The login, unless a recent look found none: that answer stands for half a minute.
fn credentials_with_backoff(env: &Env, files: &Files, now: i64) -> Fast<Option<Credentials>> {
    let source = credentials_source(env)?;
    let lock = std::fs::read_to_string(&files.credentials_lock).ok().and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
    let is_backing_off = lock.as_ref().and_then(Value::as_object).is_some_and(|lock| {
        let blocked_until = lock.get("blockedUntil").filter(|value| value.is_number()).and_then(Value::as_f64);
        lock.get("source").and_then(Value::as_str) == Some(&source)
            && blocked_until.is_some_and(|until| until > now as f64 && until <= (now + LOCK_MAX_AGE) as f64)
    });
    if is_backing_off {
        return Ok(None);
    }
    let credentials = read_credentials(env)?;
    if credentials.is_none() {
        write_file(&files.credentials_lock, &stringify(&json!({"blockedUntil": now + LOCK_MAX_AGE, "source": source})));
    }
    Ok(credentials)
}

/// The cache file as it stands, read once before anything is written.
struct CacheFile {
    modified_ms: f64,
    /// `None` when the contents are not a cache the original would accept.
    parsed: Option<(Answer, Option<String>)>,
}

fn read_cache_file(files: &Files) -> Fast<Option<CacheFile>> {
    let (Some(modified_ms), Ok(bytes)) = (modified_ms(&files.cache), std::fs::read(&files.cache)) else {
        return Ok(None);
    };
    let Ok(raw) = String::from_utf8(bytes) else {
        return unsupported("usage cache this port cannot judge");
    };
    let parsed = parse_cache(&raw);
    // A reset time this port cannot read as a date might still be one to the original.
    let has_odd_date = parsed.as_ref().is_some_and(|(answer, _)| WINDOWS.iter().any(|(reset, _)| answer.has(reset) && answer.reset_ms(reset).is_none()));
    if has_odd_date {
        return unsupported("usage cache this port cannot judge");
    }
    Ok(Some(CacheFile { modified_ms, parsed }))
}

/// The last good cache when it settles any of the wanted fields, carrying
/// the error for the rest; else the error alone.
fn stale_or_error(error: UsageError, cache: Option<&CacheFile>, fingerprints: Option<&(String, String)>, now: i64, wanted: &[&str]) -> Answer {
    let stale = cache.and_then(|file| {
        let (answer, token_hash) = file.parsed.as_ref()?;
        let is_same_login = fingerprints.is_none_or(|(preferred, access)| token_hash.as_deref() == Some(preferred) || token_hash.as_deref() == Some(access));
        (is_same_login && answer.error.is_none()).then(|| (answer.clone().without_reset_windows(now), file.modified_ms))
    });
    match stale {
        Some((mut answer, modified_ms)) if wanted.is_empty() || wanted.iter().any(|field| answer.settles(field)) => {
            if !answer.settles_all(wanted) {
                answer.error = Some(error);
            }
            let age = now - (modified_ms / 1000.0).floor() as i64;
            answer.is_stale_fallback = age.abs() >= CACHE_MAX_AGE + LOCK_MAX_AGE;
            answer.fetched_at_ms = Some(modified_ms);
            answer
        }
        _ => Answer::failed(error),
    }
}

/// Gets usage that settles the `wanted` fields: from the cache while it is
/// fresh, else from the API, else whatever the last good cache still offers.
pub fn fetch(env: &Env, wanted: &[&str]) -> Fast<Answer> {
    // Everything this port cannot judge is found before anything is written.
    let directory = resolved_config_dir(env)?;
    let name = |suffix: &str| env.cache_dir().join(format!("usage-{}.{suffix}", fingerprint(&directory)));
    let files = Files { cache: name("json"), lock: name("lock"), credentials_lock: name("credentials.lock") };
    check_node_environment(env)?;
    let proxy = proxy_address(env)?;
    let cache = read_cache_file(&files)?;
    let now = env.clock_ms().div_euclid(1000);

    let credentials = credentials_with_backoff(env, &files, now)?;
    let fingerprints = credentials.as_ref().map(Credentials::fingerprints);
    if let Some(file) = cache.as_ref().filter(|file| (now - (file.modified_ms / 1000.0).floor() as i64).abs() < CACHE_MAX_AGE) {
        if let Some((answer, token_hash)) = &file.parsed {
            let is_same_login =
                fingerprints.as_ref().is_none_or(|(preferred, access)| token_hash.as_deref() == Some(preferred) || token_hash.as_deref() == Some(access));
            if answer.error.is_none() && is_same_login && answer.settles_all(wanted) {
                return Ok(Answer { fetched_at_ms: Some(file.modified_ms), ..answer.clone() });
            }
        }
    }
    let failed = |error| Ok(stale_or_error(error, cache.as_ref(), fingerprints.as_ref(), now, wanted));
    let Some(credentials) = credentials else {
        return failed(UsageError::NoCredentials);
    };
    if let Some((_, error)) = active_lock(&files, now) {
        return failed(error);
    }

    let in_flight = write_lock(&files, (now + LOCK_MAX_AGE) as f64, UsageError::Timeout);
    let body = match fetch_from_api(&credentials.access, proxy.as_ref(), env) {
        Fetched::Body(body) => body,
        Fetched::RateLimited(seconds) => {
            write_lock(&files, now as f64 + seconds, UsageError::RateLimited);
            return failed(UsageError::RateLimited);
        }
        Fetched::Failed => return failed(UsageError::ApiError),
    };
    let Some(mut answer) = parse_response(&body).filter(|answer| answer.has("sessionUsage") || answer.has("weeklyUsage")) else {
        write_lock(&files, (now + LOCK_MAX_AGE) as f64, UsageError::ParseError);
        return failed(UsageError::ParseError);
    };
    let mut stored = answer.fields.clone();
    if let Some((preferred, _)) = &fingerprints {
        stored.insert("tokenHash".into(), json!(preferred));
    }
    write_file(&files.cache, &stringify(&Value::Object(stored)));
    // The lock stays when the answer lacks a wanted field, so the next render does not ask again at once.
    if answer.settles_all(wanted) && std::fs::read_to_string(&files.lock).is_ok_and(|contents| contents == in_flight) {
        let _ = std::fs::remove_file(&files.lock);
    }
    answer.fetched_at_ms = Some(env.clock_ms() as f64);
    Ok(answer)
}
