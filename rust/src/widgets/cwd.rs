//! The `current-working-dir` widget.

use super::{labeled, Context};
use crate::jsnum::parse_int;
use crate::settings::Item;
use crate::unsupported::Fast;
use crate::uri::{encode_path, hyperlink};
use crate::width::grapheme;

const IDE_LINK_MODES: [&str; 3] = ["vscode", "cursor", "zed"];

fn is_path_separator(character: char) -> bool {
    character == '/' || character == '\\'
}

/// The separator a rebuilt path uses: a backslash only for paths that hold
/// backslashes and no forward slash.
fn output_separator(path: &str) -> char {
    if path.contains('\\') && !path.contains('/') {
        '\\'
    } else {
        '/'
    }
}

/// Replaces a leading home directory with `~`, only on a path-segment boundary.
fn abbreviate_home(path: &str, home: &str) -> String {
    if path == home {
        return "~".to_string();
    }
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && rest.starts_with(is_path_separator) => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// Fish-shell style: the first and last segments in full, the ones between cut
/// to their first character (two for hidden directories).
fn fish_style(path: &str, home: &str) -> String {
    let separator = output_separator(path);
    let normalized = abbreviate_home(path, home);
    let parts: Vec<&str> = normalized.split(is_path_separator).filter(|part| !part.is_empty()).collect();
    let abbreviated: Vec<&str> = parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            if index == 0 || index == parts.len() - 1 {
                return *part;
            }
            // Whole graphemes, so an emoji or accented letter is not cut in half.
            let first = grapheme(part);
            let second = grapheme(&part[first.len()..]);
            &part[..if first == "." { first.len() + second.len() } else { first.len() }]
        })
        .collect();
    let root_length = normalized.len() - normalized.trim_start_matches(is_path_separator).len();
    format!("{}{}", &normalized[..root_length], abbreviated.join(&separator.to_string()))
}

/// Keeps the last `segments` path segments behind a `...`.
fn keep_last_segments(path: &str, segments: usize) -> String {
    let separator = output_separator(path);
    let parts: Vec<&str> = path.split(is_path_separator).filter(|part| !part.is_empty()).collect();
    let has_home = parts.first() == Some(&"~");
    let kept = if has_home { &parts[1..] } else { &parts[..] };
    if kept.len() <= segments {
        return path.to_string();
    }
    let prefix = if has_home { format!("~{separator}") } else { String::new() };
    format!("{prefix}...{separator}{}", kept[kept.len() - segments..].join(&separator.to_string()))
}

/// The URL a link mode opens for a POSIX path; `None` when the path cannot be linked.
fn link_target(path: &str, mode: &str) -> Option<String> {
    if !path.starts_with('/') || path.starts_with("//") {
        // Relative, UNC and drive-letter paths take branches this port leaves out.
        return None;
    }
    Some(if mode == "file" { format!("file://{}", encode_path(path)) } else { format!("{mode}://file{}", encode_path(path)) })
}

/// Whether the path is one the link builder above handles the way the original does.
fn is_plain_posix_path(path: &str) -> bool {
    path.starts_with('/') && !path.starts_with("//")
}

/// Renders the widget.
pub fn render(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let Some(cwd) = context.status.cwd().filter(|cwd| !cwd.is_empty()) else {
        return Ok(None);
    };
    let home = context.env.home.to_str().unwrap_or_default();
    let segments = item.meta("segments").filter(|text| !text.is_empty()).and_then(parse_int).filter(|count| *count > 0);
    let display = if item.flag("fishStyle") {
        fish_style(cwd, home)
    } else {
        let path = if item.flag("abbreviateHome") { abbreviate_home(cwd, home) } else { cwd.to_string() };
        match segments {
            Some(count) => keep_last_segments(&path, usize::try_from(count).unwrap_or(usize::MAX)),
            None => path,
        }
    };
    let symbol = item.character.as_deref().filter(|symbol| !symbol.is_empty()).map(|symbol| format!("{symbol} ")).unwrap_or_default();
    let text = format!("{symbol}{}", labeled(item, "cwd: ", &display));
    let mode = item.meta("linkTo").filter(|mode| *mode == "file" || IDE_LINK_MODES.contains(mode));
    let Some(mode) = mode else {
        return Ok(Some(text));
    };
    if !is_plain_posix_path(cwd) {
        return crate::unsupported::unsupported("link to a non-POSIX working directory");
    }
    Ok(Some(match link_target(cwd, mode) {
        Some(url) => hyperlink(&url, &text),
        None => text,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::testing::{env, render_with};

    fn cwd(options: &str, path: &str) -> Option<String> {
        render_with(&format!(r#"{{"id":"1","type":"current-working-dir"{options}}}"#), &format!(r#"{{"cwd":"{path}"}}"#), &env()).unwrap()
    }

    #[test]
    fn plain_and_home_abbreviated_paths() {
        assert_eq!(cwd("", "/srv/app").as_deref(), Some("cwd: /srv/app"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"abbreviateHome":"true"}"#, "/home/u/code/app").as_deref(), Some("~/code/app"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"abbreviateHome":"true"}"#, "/home/u").as_deref(), Some("~"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"abbreviateHome":"true"}"#, "/home/user2/x").as_deref(), Some("/home/user2/x"));
        assert_eq!(cwd("", ""), None);
        assert_eq!(cwd(r#","character":">","metadata":{"label":"in "}"#, "/a").as_deref(), Some("> in /a"));
    }

    #[test]
    fn fish_style_abbreviates_middle_segments() {
        let fish = r#","rawValue":true,"metadata":{"fishStyle":"true"}"#;
        assert_eq!(cwd(fish, "/home/u/work/WebApp").as_deref(), Some("~/w/WebApp"));
        assert_eq!(cwd(fish, "/var/.hidden/lib/app").as_deref(), Some("/var/.h/l/app"));
        assert_eq!(cwd(fish, "/").as_deref(), Some("/"));
        assert_eq!(cwd(fish, "/one").as_deref(), Some("/one"));
        assert_eq!(fish_style("C:\\Users\\me\\x", "/home/u"), "C:\\U\\m\\x");
        assert_eq!(fish_style("/a/./b", "/home/u"), "/a/./b");
    }

    #[test]
    fn segments_keep_the_tail() {
        let two = r#","rawValue":true,"metadata":{"segments":"2"}"#;
        assert_eq!(cwd(two, "/a/b/c/d").as_deref(), Some(".../c/d"));
        assert_eq!(cwd(two, "/a/b").as_deref(), Some("/a/b"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"segments":"1","abbreviateHome":"true"}"#, "/home/u/a/b").as_deref(), Some("~/.../b"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"segments":"0"}"#, "/a/b/c").as_deref(), Some("/a/b/c"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"segments":"x"}"#, "/a/b/c").as_deref(), Some("/a/b/c"));
    }

    #[test]
    fn links_wrap_the_text() {
        let file = cwd(r#","rawValue":true,"metadata":{"linkTo":"file"}"#, "/srv/my app").unwrap();
        assert_eq!(file, "\x1b]8;;file:///srv/my%20app\x1b\\/srv/my app\x1b]8;;\x1b\\");
        let zed = cwd(r#","rawValue":true,"metadata":{"linkTo":"zed"}"#, "/srv/a#b").unwrap();
        assert!(zed.starts_with("\x1b]8;;zed://file/srv/a%23b\x1b\\"));
        assert_eq!(cwd(r#","rawValue":true,"metadata":{"linkTo":"emacs"}"#, "/srv/app").as_deref(), Some("/srv/app"));
        let relative = render_with(r#"{"id":"1","type":"current-working-dir","metadata":{"linkTo":"file"}}"#, r#"{"cwd":"relative/dir"}"#, &env());
        assert!(relative.is_err());
        assert_eq!(link_target("//host/share", "file"), None);
    }
}
