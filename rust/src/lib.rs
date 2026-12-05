//! A fast path for the [ccstatusline](https://github.com/sirmalloc/ccstatusline)
//! status line.
//!
//! [`render`] reproduces, byte for byte, what ccstatusline 2.2.34 prints for
//! the widgets and options this crate implements. For anything else it
//! returns an [`unsupported::Unsupported`], and the binary then runs the Node
//! original with the same input, so behaviour never differs: only speed does.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod ansi;
pub mod claude;
pub mod color;
pub mod command;
pub mod delegate;
pub mod env;
pub mod git;
pub mod jsnum;
pub mod json;
pub mod jstext;
pub mod render;
pub mod settings;
pub mod status;
pub mod termwidth;
pub mod transcript;
pub mod unsupported;
pub mod uri;
pub mod usage;
pub mod widgets;
pub mod width;
#[allow(missing_docs)]
pub mod width_tables;

use std::path::PathBuf;

use env::Env;
use unsupported::{unsupported, Fast};

/// Renders the status line for a payload, or declines.
///
/// `arguments` are the command-line arguments: none, or `--config <path>`.
pub fn render(arguments: &[String], input: &str, env: &Env) -> Fast<String> {
    let config_path = match arguments {
        [] => None,
        [flag, path] if flag == "--config" && !path.starts_with("--") => Some(PathBuf::from(path)),
        _ => return unsupported("command-line arguments"),
    };
    if input.trim().is_empty() {
        return unsupported("no input");
    }
    if env.home.as_os_str().is_empty() {
        return unsupported("no home directory");
    }
    let status = status::Status::parse(input)?;
    let settings_path = config_path.unwrap_or_else(|| env.home.join(".config/ccstatusline/settings.json"));
    let Ok(settings_text) = std::fs::read_to_string(settings_path) else {
        return unsupported("settings.json is unreadable");
    };
    let settings = settings::parse(&settings_text)?;
    let session_id = status.session_id().ok().flatten();
    let width = termwidth::terminal_width(env, session_id, settings.width_cache_ttl_seconds)?;
    let shared = widgets::Shared::default();
    let context = widgets::Context { status: &status, settings: &settings, env, shared: &shared, terminal_width: width };
    render::render_lines(&context)
}
