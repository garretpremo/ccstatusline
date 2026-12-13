//! The widgets this port renders, and the registry that tells the renderer
//! what each one is: its default color, and whether its configuration uses an
//! option only the original implements.

mod basic;
mod cache;
mod command;
mod compaction;
mod context_bar;
mod context_size;
mod cwd;
mod effort;
mod git;
mod memory;
mod tokens;
mod usage;

use std::cell::OnceCell;

use crate::env::Env;
use crate::settings::{Item, Settings};
use crate::status::Status;
use crate::transcript::{analyze, Analysis, Options, Parser};
use crate::unsupported::{unsupported, Fast};

/// Work shared by the widgets of one render, done at most once.
#[derive(Debug, Default)]
pub struct Shared {
    transcript: OnceCell<Option<Vec<u8>>>,
    analysis: OnceCell<Fast<Option<Analysis>>>,
    /// Git queries already made.
    pub git: crate::git::Git,
    usage: OnceCell<Fast<Option<crate::usage::Usage>>>,
    /// Custom command results already obtained.
    pub commands: crate::command::Memory,
    block_start: OnceCell<Fast<Option<i64>>>,
}

/// What a widget can read while rendering.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// The status payload.
    pub status: &'a Status,
    /// The loaded settings.
    pub settings: &'a Settings,
    /// The process environment.
    pub env: &'a Env,
    /// Results shared between widgets.
    pub shared: &'a Shared,
    /// The terminal's width in columns, when there is a terminal.
    pub terminal_width: Option<usize>,
}

impl<'a> Context<'a> {
    fn has_widget(&self, kind: &str) -> bool {
        self.settings.lines.iter().flatten().any(|item| item.kind == kind)
    }

    /// The transcript's bytes: `None` when the payload names no transcript,
    /// empty when it names one that cannot be read.
    pub fn transcript(&self) -> Option<&'a [u8]> {
        let bytes = self.shared.transcript.get_or_init(|| {
            let path = self.status.transcript_path().filter(|path| !path.is_empty())?;
            Some(std::fs::read(path).unwrap_or_default())
        });
        bytes.as_deref()
    }

    /// The rate-limit usage the usage widgets show.
    pub fn usage(&self) -> Fast<Option<&'a crate::usage::Usage>> {
        let usage = self.shared.usage.get_or_init(|| {
            let last_response = match self.transcript() {
                Some(bytes) => crate::transcript::last_response_ms(bytes)?,
                None => None,
            };
            crate::usage::resolve(self.status, self.settings, self.env, last_response)
        });
        usage.as_ref().map(Option::as_ref).map_err(Clone::clone)
    }

    /// The start of the current 5-hour block, from every recent transcript.
    pub fn block_start(&self) -> Fast<Option<i64>> {
        self.shared.block_start.get_or_init(|| crate::blocks::block_start(self.env)).clone()
    }

    /// The transcript scan, when the payload names a transcript.
    pub fn analysis(&self) -> Fast<Option<&'a Analysis>> {
        let analysis = self.shared.analysis.get_or_init(|| {
            let Some(bytes) = self.transcript() else {
                return Ok(None);
            };
            let has_duration = self.status.section_number("cost", "total_duration_ms").is_some_and(|duration| duration.is_finite() && duration >= 0.0);
            let options = Options {
                session_duration: self.has_widget("session-clock") && !has_duration,
                effort: self.has_widget("thinking-effort") && effort::needs_transcript(self.status),
            };
            let parser = if cfg!(feature = "reference-scan") { Parser::Reference } else { Parser::Selective };
            analyze(bytes, options, parser).map(Some)
        });
        analysis.as_ref().map(Option::as_ref).map_err(Clone::clone)
    }
}

/// The label a widget shows before its value, unless the item asks for the
/// raw value. `metadata.label` replaces the default label.
pub fn labeled(item: &Item, default_label: &str, value: &str) -> String {
    if item.raw_value {
        value.to_string()
    } else {
        format!("{}{value}", item.meta("label").unwrap_or(default_label))
    }
}

/// A widget's default color; `None` for a type this port does not render.
pub fn default_color(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "custom-text" | "custom-command" | "tokens-output" => "white",
        "model" | "claude-session-id" | "free-memory" | "tokens-cached" | "tokens-total" | "git-ahead-behind" | "output-style" => "cyan",
        "version" | "terminal-width" | "context-length" | "context-window" => "brightBlack",
        "vim-mode" | "cache-read" => "green",
        "fast-mode" | "worktree-mode" | "worktree-name" | "worktree-branch" | "worktree-original-branch" => "yellow",
        "current-working-dir" | "tokens-input" | "context-bar" => "blue",
        "compaction-counter" | "git-changes" | "session-clock" | "cache-write" => "yellow",
        "session-usage" | "weekly-usage" | "reset-timer" => "brightBlue",
        "thinking-effort" | "git-branch" => "magenta",
        _ => return None,
    })
}

/// Declines an item whose type or options need the original.
pub fn check_item(item: &Item) -> Fast<()> {
    if item.is_separator_kind() {
        return Ok(());
    }
    if default_color(&item.kind).is_none() {
        return unsupported(format!("widget type {}", item.kind));
    }
    match item.kind.as_str() {
        "thinking-effort" => effort::check(item),
        _ => Ok(()),
    }
}

/// Whether the widget colors some runs of its own text.
pub fn colors_only_its_runs(item: &Item) -> bool {
    item.kind == "thinking-effort" && item.flag("levelColors")
}

/// Whether the widget's text carries its own colors, which the renderer then
/// leaves the foreground to.
pub fn preserves_colors(item: &Item) -> bool {
    item.is_command() && item.preserve_colors
}

/// Renders one widget to its text, before colors and padding. `None` means
/// the widget shows nothing.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    match item.kind.as_str() {
        "custom-text" => Ok(Some(item.custom_text.clone().unwrap_or_default())),
        "custom-command" => command::render(item, context),
        "model" => basic::model(item, context),
        "claude-session-id" => basic::session_id(item, context),
        "output-style" => Ok(basic::output_style(item, context)),
        "version" => Ok(basic::version(item, context)),
        "vim-mode" => basic::vim_mode(item, context),
        "fast-mode" => Ok(basic::fast_mode(item, context)),
        "worktree-mode" => Ok(basic::worktree_mode(item, context)),
        "worktree-name" | "worktree-branch" | "worktree-original-branch" => Ok(basic::worktree_field(item, context)),
        "terminal-width" => basic::terminal_width(item, context),
        "current-working-dir" => cwd::render(item, context),
        "free-memory" => memory::render(item, context),
        "tokens-input" | "tokens-output" | "tokens-cached" | "tokens-total" => tokens::render(item, context),
        "context-bar" => context_bar::render(item, context),
        "context-length" => context_size::length(item, context),
        "context-window" => context_size::window(item, context),
        "cache-read" | "cache-write" => cache::render(item, context),
        "compaction-counter" => compaction::render(item, context),
        "thinking-effort" => effort::render(item, context),
        "git-branch" => git::branch(item, context),
        "git-ahead-behind" => git::ahead_behind(item, context),
        "git-changes" => git::changes(item, context),
        "session-usage" | "weekly-usage" => usage::percent(item, context),
        "reset-timer" => usage::reset_timer(item, context),
        "session-clock" => usage::session_clock(item, context),
        other => unsupported(format!("widget type {other}")),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::path::PathBuf;

    /// Renders one item against a payload with default settings.
    pub fn render_with(item_json: &str, payload: &str, env: &Env) -> Fast<Option<String>> {
        let settings = crate::settings::parse(&format!(r#"{{"version":4,"lines":[[{item_json}]]}}"#))?;
        let status = Status::parse(payload)?;
        let shared = Shared::default();
        let context = Context { status: &status, settings: &settings, env, shared: &shared, terminal_width: Some(120) };
        check_item(&settings.lines[0][0])?;
        render(&settings.lines[0][0], &context)
    }

    /// An environment rooted at `/home/u`.
    pub fn env() -> Env {
        Env { home: PathBuf::from("/home/u"), now_ms: 1_800_000_000_000, ..Env::default() }
    }

    /// Writes a transcript to a temporary file and returns its path.
    pub fn transcript_file(name: &str, lines: &[&str]) -> String {
        let path = std::env::temp_dir().join(format!("ccsl-rs-{name}-{}.jsonl", std::process::id()));
        std::fs::write(&path, lines.join("\n")).unwrap();
        path.to_str().unwrap().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{env, render_with};
    use super::*;

    #[test]
    fn unknown_types_decline_and_separators_pass() {
        assert!(render_with(r#"{"id":"1","type":"jj-bookmarks"}"#, "{}", &env()).is_err());
        let separator = Item { kind: "flex-separator".into(), ..Item::default() };
        assert!(check_item(&separator).is_ok());
        let (status, settings, shared) = (Status::parse("{}").unwrap(), crate::settings::parse(r#"{"version":4,"lines":[[]]}"#).unwrap(), Shared::default());
        let context = Context { status: &status, settings: &settings, env: &env(), shared: &shared, terminal_width: None };
        assert!(render(&separator, &context).is_err());
        assert!(!colors_only_its_runs(&separator));
        assert!(context.transcript().is_none());
        assert_eq!(context.analysis().unwrap(), None);
    }

    #[test]
    fn custom_text_and_labels() {
        assert_eq!(render_with(r#"{"id":"1","type":"custom-text","customText":"hi"}"#, "{}", &env()).unwrap().as_deref(), Some("hi"));
        assert_eq!(render_with(r#"{"id":"1","type":"custom-text"}"#, "{}", &env()).unwrap().as_deref(), Some(""));
        let item = Item { metadata: [("label".to_string(), "M=".to_string())].into(), ..Item::default() };
        assert_eq!(labeled(&item, "Model: ", "x"), "M=x");
        assert_eq!(labeled(&Item { raw_value: true, ..item }, "Model: ", "x"), "x");
    }
}
