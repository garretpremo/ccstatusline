//! The `custom-command` widget: a shell command's output.

use super::Context;
use crate::ansi::{splits_a_character, strip_sgr, truncate, visible_text};
use crate::command::{run, Outcome, Request};
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};

/// Milliseconds a command may run when the item sets no timeout.
const DEFAULT_TIMEOUT_MS: f64 = 1000.0;

/// Runs the item's command with the status payload on its standard input.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let Some(command) = item.command_path.as_deref().filter(|command| !command.is_empty()) else {
        return Ok(None);
    };
    let request = Request {
        command,
        input: &context.status.command_input(context.terminal_width),
        timeout_ms: item.timeout.unwrap_or(DEFAULT_TIMEOUT_MS),
        ttl_seconds: context.settings.command_cache_ttl_seconds,
        session_id: context.status.raw_text("session_id"),
        terminal_width: context.terminal_width,
    };
    let stdout = match run(&request, context.env, &context.shared.commands)? {
        Outcome::Output(stdout) => stdout,
        Outcome::Failed(marker) => return Ok(Some(marker)),
    };
    if splits_a_character(&stdout) {
        return unsupported("command output with an escape the original cuts mid-character");
    }
    let output = if item.preserve_colors { stdout } else { visible_text(&stdout) };
    if visible_text(&output).is_empty() {
        return Ok(None);
    }
    let truncated = match item.max_width.filter(|max_width| *max_width > 0.0) {
        Some(max_width) => truncate(&output, max_width, true)?,
        None => return Ok(Some(output)),
    };
    // A cut can drop the command's own trailing reset, so close what it left open.
    let reset = if truncated != output && strip_sgr(&truncated) != truncated { "\x1b[0m" } else { "" };
    Ok(Some(truncated + reset).filter(|text| !text.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{env, render_with};

    fn command(options: &str) -> Option<String> {
        render_with(&format!(r#"{{"id":"1","type":"custom-command"{options}}}"#), r#"{"session_id":"s","n":1.0}"#, &env()).unwrap()
    }

    #[test]
    fn output_is_shown_without_its_escapes_unless_colors_are_kept() {
        assert_eq!(command(r#","commandPath":"cat""#).as_deref(), Some(r#"{"session_id":"s","n":1,"terminal_width":120}"#));
        assert_eq!(command(r#","commandPath":"printf '\\033[31mred\\033[0m'""#).as_deref(), Some("red"));
        assert_eq!(command(r#","commandPath":"printf '\\033[31mred\\033[0m'","preserveColors":true"#).as_deref(), Some("\x1b[31mred\x1b[0m"));
        assert_eq!(command(r#","commandPath":"printf '\\033[31m\\033[0m'","preserveColors":true"#), None);
        assert_eq!(command(r#","commandPath":"exit 2""#).as_deref(), Some("[Exit: 2]"));
        assert_eq!(command(r#","commandPath":"""#), None);
        assert_eq!(command(""), None);
    }

    #[test]
    fn max_width_cuts_and_closes_open_colors() {
        assert_eq!(command(r#","commandPath":"echo abcdefgh","maxWidth":6"#).as_deref(), Some("abc..."));
        assert_eq!(command(r#","commandPath":"echo abcdefgh","maxWidth":0"#).as_deref(), Some("abcdefgh"));
        assert_eq!(
            command(r#","commandPath":"printf '\\033[31mabcdefgh\\033[0m'","maxWidth":6,"preserveColors":true"#).as_deref(),
            Some("\x1b[31mabc...\x1b[0m")
        );
    }
}
