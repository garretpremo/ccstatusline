//! The status JSON Claude Code pipes to the status line.
//!
//! [`Status::parse`] checks the payload against the same shape the original
//! validates, declining where that validation would fail or coerce, so every
//! later read can trust what it finds.

use serde_json::Value;

use crate::ansi::guard;
use crate::json::{object, opt_object, opt_str, stringify, Object};
use crate::unsupported::{unsupported, Fast};

/// A validated status payload.
#[derive(Debug, Clone)]
pub struct Status {
    root: Object,
}

/// A number field: absent or null reads as `None`. A string would be coerced
/// by the original, which this port leaves to it.
fn number(object: &Object, key: &str) -> Fast<Option<f64>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => Ok(number.as_f64()),
        Some(_) => unsupported(format!("{key} is not a number")),
    }
}

fn check_numbers(object: &Object, keys: &[&str]) -> Fast<()> {
    keys.iter().try_for_each(|key| number(object, key).map(drop))
}

fn check_strings(object: &Object, keys: &[&str]) -> Fast<()> {
    keys.iter().try_for_each(|key| opt_str(object, key).map(drop))
}

fn check_period(limits: &Object, key: &str, nullable: bool) -> Fast<()> {
    match opt_object(limits, key, nullable)? {
        Some(period) => check_numbers(period, &["used_percentage", "resets_at", "used_usd", "limit_usd"]),
        None => Ok(()),
    }
}

impl Status {
    /// Parses and validates the payload text.
    ///
    /// ```
    /// use ccstatusline_rust::status::Status;
    /// let status = Status::parse(r#"{"session_id":"abc","model":{"display_name":"Opus"}}"#).unwrap();
    /// assert_eq!(status.session_id().unwrap(), Some("abc"));
    /// assert!(Status::parse("[]").is_err());
    /// ```
    pub fn parse(text: &str) -> Fast<Self> {
        let Ok(value) = serde_json::from_str::<Value>(text) else {
            return unsupported("status JSON does not parse");
        };
        let root = object(&value, "status JSON")?.clone();
        check_strings(&root, &["hook_event_name", "session_id", "transcript_path", "cwd"])?;
        let is_hook = matches!(opt_str(&root, "hook_event_name")?, Some("PreToolUse" | "UserPromptSubmit"));
        if is_hook && opt_str(&root, "session_id")?.is_some_and(|id| !id.is_empty()) {
            return unsupported("hook payload");
        }
        match root.get("model") {
            None | Some(Value::String(_)) => {}
            Some(Value::Object(model)) => check_strings(model, &["id", "display_name"])?,
            Some(_) => return unsupported("model is invalid"),
        }
        if let Some(workspace) = opt_object(&root, "workspace", true)? {
            check_strings(workspace, &["current_dir", "project_dir"])?;
        }
        if !matches!(root.get("version"), None | Some(Value::Null | Value::String(_))) {
            return unsupported("version is invalid");
        }
        if let Some(style) = opt_object(&root, "output_style", true)? {
            check_strings(style, &["name"])?;
        }
        if let Some(effort) = opt_object(&root, "effort", true)? {
            if !matches!(effort.get("level"), None | Some(Value::Null | Value::String(_))) {
                return unsupported("effort level is invalid");
            }
        }
        if let Some(cost) = opt_object(&root, "cost", true)? {
            let keys = ["total_cost_usd", "total_duration_ms", "total_api_duration_ms", "total_lines_added", "total_lines_removed"];
            if keys.iter().any(|key| cost.get(*key).is_some_and(Value::is_null)) {
                return unsupported("cost field is null");
            }
            check_numbers(cost, &keys)?;
        }
        if let Some(window) = opt_object(&root, "context_window", true)? {
            check_numbers(window, &["context_window_size", "total_input_tokens", "total_output_tokens", "used_percentage", "remaining_percentage"])?;
            match window.get("current_usage") {
                None | Some(Value::Null | Value::Number(_)) => {}
                Some(Value::Object(usage)) => {
                    let keys = ["input_tokens", "output_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"];
                    if keys.iter().any(|key| usage.get(*key).is_some_and(Value::is_null)) {
                        return unsupported("current_usage field is null");
                    }
                    check_numbers(usage, &keys)?;
                }
                Some(_) => return unsupported("current_usage is invalid"),
            }
        }
        if let Some(vim) = opt_object(&root, "vim", true)? {
            check_strings(vim, &["mode"])?;
        }
        if let Some(worktree) = opt_object(&root, "worktree", true)? {
            check_strings(worktree, &["name", "path", "branch", "original_cwd", "original_branch"])?;
        }
        if let Some(limits) = opt_object(&root, "rate_limits", true)? {
            check_period(limits, "five_hour", false)?;
            check_period(limits, "seven_day", false)?;
            check_period(limits, "seven_day_sonnet", true)?;
            check_period(limits, "seven_day_opus", true)?;
            check_period(limits, "spend_limit", true)?;
            if let Some(spend) = opt_object(limits, "spend_limit", true)? {
                if !matches!(spend.get("period"), None | Some(Value::Null | Value::String(_))) {
                    return unsupported("spend_limit period is invalid");
                }
            }
        }
        Ok(Self { root })
    }

    fn text(&self, key: &str) -> Fast<Option<&str>> {
        let text = self.root.get(key).and_then(Value::as_str);
        if let Some(text) = text {
            guard(text, key)?;
        }
        Ok(text)
    }

    /// The payload as the original pipes it to a custom command: re-serialized
    /// the way JavaScript would, with the terminal width added when known.
    pub fn command_input(&self, terminal_width: Option<usize>) -> String {
        let mut root = self.root.clone();
        if let Some(width) = terminal_width {
            root.insert("terminal_width".into(), Value::from(width));
        }
        stringify(&Value::Object(root))
    }

    /// A top-level string as it arrived, for uses that never print it.
    pub fn raw_text(&self, key: &str) -> Option<&str> {
        self.root.get(key).and_then(Value::as_str)
    }

    /// The session id.
    pub fn session_id(&self) -> Fast<Option<&str>> {
        self.text("session_id")
    }

    /// The session's working directory.
    pub fn cwd(&self) -> Fast<Option<&str>> {
        self.text("cwd")
    }

    /// Path of the session transcript. Not printed, so not guarded.
    pub fn transcript_path(&self) -> Option<&str> {
        self.root.get("transcript_path").and_then(Value::as_str)
    }

    /// The model's display name, falling back to its id.
    pub fn model_name(&self) -> Fast<Option<&str>> {
        let name = match self.root.get("model") {
            Some(Value::String(name)) => Some(name.as_str()),
            Some(Value::Object(model)) => model.get("display_name").or_else(|| model.get("id")).and_then(Value::as_str),
            _ => None,
        };
        if let Some(name) = name {
            guard(name, "model name")?;
        }
        Ok(name)
    }

    /// The `effort` object's `level`: `None` when the payload does not report
    /// one, `Some(None)` when it reports `null`, else the level text.
    pub fn effort_level(&self) -> Option<Option<&str>> {
        let level = self.section("effort")?.get("level")?;
        Some(level.as_str())
    }

    /// Whether the payload names a model in a way the original would try to
    /// read a context size out of.
    pub fn has_model_identifier(&self) -> bool {
        match self.root.get("model") {
            Some(Value::String(name)) => !name.trim().is_empty(),
            Some(Value::Object(model)) => {
                let trimmed = |key: &str| model.get(key).and_then(Value::as_str).map(str::trim);
                match (trimmed("id"), trimmed("display_name")) {
                    (Some(id), _) => !id.is_empty(),
                    (None, Some(name)) => !name.is_empty(),
                    (None, None) => false,
                }
            }
            _ => false,
        }
    }

    /// A nested object, with null read as absent.
    pub fn section(&self, key: &str) -> Option<&Object> {
        self.root.get(key).and_then(Value::as_object)
    }

    /// A number inside a nested object.
    pub fn section_number(&self, section: &str, key: &str) -> Option<f64> {
        self.section(section)?.get(key)?.as_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_payloads_expose_their_fields() {
        let status = Status::parse(
            r#"{"session_id":"s","cwd":"/tmp/x","transcript_path":"/t.jsonl","model":"opus","workspace":null,"version":null,
                "output_style":{"name":"default"},"effort":{"level":null},"cost":{"total_duration_ms":5},
                "context_window":{"context_window_size":200000,"current_usage":{"input_tokens":1},"used_percentage":null},
                "vim":{"mode":"NORMAL"},"worktree":{"name":"w"},"fast_mode":"whatever","prompt_cache":7,
                "rate_limits":{"five_hour":{"used_percentage":12.5,"resets_at":1800000000},"seven_day_opus":null,"spend_limit":{"period":"month"}}}"#,
        )
        .unwrap();
        assert_eq!(status.cwd().unwrap(), Some("/tmp/x"));
        assert_eq!(status.transcript_path(), Some("/t.jsonl"));
        assert_eq!(status.model_name().unwrap(), Some("opus"));
        assert_eq!(status.section_number("context_window", "context_window_size"), Some(200000.0));
        assert_eq!(status.section_number("context_window", "used_percentage"), None);
        assert_eq!(status.section_number("missing", "x"), None);
        let by_id = Status::parse(r#"{"model":{"id":"claude-x"}}"#).unwrap();
        assert_eq!(by_id.model_name().unwrap(), Some("claude-x"));
        assert_eq!(Status::parse("{}").unwrap().model_name().unwrap(), None);
    }

    #[test]
    fn shapes_the_original_rejects_or_coerces_decline() {
        for payload in [
            "nope",
            r#"{"session_id":5}"#,
            r#"{"hook_event_name":"PreToolUse","session_id":"s"}"#,
            r#"{"model":5}"#,
            r#"{"model":{"id":5}}"#,
            r#"{"workspace":{"current_dir":5}}"#,
            r#"{"version":5}"#,
            r#"{"output_style":{"name":5}}"#,
            r#"{"effort":{"level":5}}"#,
            r#"{"cost":{"total_duration_ms":"5"}}"#,
            r#"{"cost":{"total_duration_ms":null}}"#,
            r#"{"context_window":{"current_usage":"x"}}"#,
            r#"{"context_window":{"current_usage":{"input_tokens":null}}}"#,
            r#"{"context_window":{"used_percentage":"12"}}"#,
            r#"{"vim":{"mode":5}}"#,
            r#"{"worktree":{"name":5}}"#,
            r#"{"rate_limits":{"five_hour":null}}"#,
            r#"{"rate_limits":{"seven_day":{"resets_at":"soon"}}}"#,
            r#"{"rate_limits":{"spend_limit":{"period":5}}}"#,
        ] {
            assert!(Status::parse(payload).is_err(), "{payload}");
        }
        assert!(Status::parse(r#"{"hook_event_name":"Stop","session_id":"s"}"#).is_ok());
        let odd = Status::parse(&format!(r#"{{"cwd":"/tmp/{}"}}"#, '\u{e9}')).unwrap();
        assert!(odd.cwd().is_err());
        let odd_model = Status::parse(&format!(r#"{{"model":"{}"}}"#, '\u{e9}')).unwrap();
        assert!(odd_model.model_name().is_err());
    }
}
