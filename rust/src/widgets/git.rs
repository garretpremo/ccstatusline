//! The git widgets: `git-branch`, `git-ahead-behind` and `git-changes`.

use super::Context;
use crate::ansi::truncate;
use crate::jsnum::parse_int;
use crate::jstext::trim;
use crate::settings::Item;
use crate::unsupported::{unsupported, Fast};
use crate::uri::{encode_path, hyperlink};
use crate::width::grapheme;

fn run(context: &Context<'_>, command: &str) -> Fast<Option<String>> {
    context.shared.git.run(command, context.status, context.env, context.settings.git_cache_ttl_seconds)
}

fn is_inside_work_tree(context: &Context<'_>) -> Fast<bool> {
    Ok(run(context, "rev-parse --is-inside-work-tree")?.as_deref() == Some("true"))
}

/// Host, owner and repository of a remote URL.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Remote {
    host: String,
    owner: String,
    repo: String,
}

fn owner_and_repo(path: &str) -> Option<(String, String)> {
    let segments: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
    let (repo, owner) = segments.split_last()?;
    (!owner.is_empty()).then(|| (owner.join("/"), (*repo).to_string()))
}

/// The scp-like form: `[user@]host:owner/repo[.git][/]`.
fn parse_scp_like(url: &str) -> Option<Remote> {
    let attempt = |rest: &str| -> Option<Remote> {
        let (host, path) = rest.split_once(':')?;
        let path = path.strip_suffix('/').filter(|stripped| !stripped.is_empty()).unwrap_or(path);
        let path = path.strip_suffix(".git").filter(|stripped| !stripped.is_empty()).unwrap_or(path);
        if host.is_empty() || path.is_empty() {
            return None;
        }
        let (owner, repo) = owner_and_repo(path)?;
        Some(Remote { host: host.to_string(), owner, repo })
    };
    let without_user = url.split_once('@').filter(|(user, _)| !user.is_empty()).map(|(_, rest)| rest);
    without_user.and_then(attempt).or_else(|| attempt(url))
}

/// A remote URL this port reads exactly as the original's URL parser does:
/// plain `http`, `https`, `ssh` or `git` with an ordinary host and path, or
/// the scp-like form. `Ok(None)` when the URL names no owner and repository.
fn parse_remote(url: &str) -> Fast<Option<Remote>> {
    let url = trim(url);
    // A line break or control character takes the original's patterns and URL
    // parser down paths this port does not follow.
    if url.contains(|character: char| character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')) {
        return unsupported("remote URL needs full URL parsing");
    }
    if url.is_empty() {
        return Ok(None);
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Ok(parse_scp_like(url));
    };
    let is_web = matches!(scheme, "http" | "https");
    if !is_web && !matches!(scheme, "ssh" | "git") {
        return unsupported("remote URL scheme");
    }
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, host_port)| host_port);
    let (host, port) = host_port.split_once(':').map_or((host_port, None), |(host, port)| (host, Some(port)));
    let plain_host = !host.is_empty() && host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-');
    let plain_path = path.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte));
    let plain_user = authority.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-._~@:".contains(&byte));
    let plain_port = port.is_none_or(|port| !port.is_empty() && port.len() <= 5 && port.bytes().all(|byte| byte.is_ascii_digit()) && !port.starts_with('0'));
    let dotted = path.split('/').any(|segment| segment == "." || segment == "..");
    if !plain_host || !plain_path || !plain_user || !plain_port || dotted {
        return unsupported("remote URL needs full URL parsing");
    }
    let default_port = if scheme == "http" { "80" } else { "443" };
    let host = match port.filter(|port| is_web && *port != default_port) {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    let path = path.split('/').filter(|segment| !segment.is_empty()).collect::<Vec<_>>().join("/");
    let path = path.strip_suffix(".git").unwrap_or(&path);
    Ok(owner_and_repo(path).map(|(owner, repo)| Remote { host, owner, repo }))
}

/// Fish-style abbreviation: every segment but the last cut to its first character.
fn abbreviate_branch(branch: &str) -> String {
    let parts: Vec<&str> = branch.split('/').collect();
    let first_character = |part: &str| grapheme(part).to_string();
    if parts.len() == 1 {
        return first_character(branch);
    }
    parts
        .iter()
        .enumerate()
        .map(|(index, part)| if index == parts.len() - 1 { (*part).to_string() } else { first_character(part) })
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether jj owns the repository: a Jujutsu workspace whose `.jj` sits in
/// git's own work tree, not one further up.
fn is_colocated_jj(context: &Context<'_>) -> Fast<bool> {
    if !context.shared.git.is_inside_jj(context.status) {
        return Ok(false);
    }
    Ok(run(context, "rev-parse --show-toplevel")?.is_some_and(|top_level| std::path::Path::new(&top_level).join(".jj").is_dir()))
}

/// The `git-branch` widget.
pub fn branch(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    let symbol = item.character.as_deref().unwrap_or("\u{2387}");
    let prefix = if symbol.is_empty() { String::new() } else { format!("{symbol} ") };
    let no_git = || if item.hides("no-git") { None } else { Some(format!("{prefix}no git")) };
    if !is_inside_work_tree(context)? {
        return Ok(no_git());
    }
    let head = run(context, "symbolic-ref HEAD")?;
    let name = head.as_deref().map(|head| head.strip_prefix("refs/heads/").unwrap_or(head));
    // A detached HEAD has no branch, so it shows its commit in parentheses,
    // unabbreviated. jj keeps git's HEAD detached in a colocated repository, on
    // a commit the user never checked out: no branch at all.
    let (reference, display) = match name {
        Some(name) => (name.to_string(), if item.flag("fishStyle") { abbreviate_branch(name) } else { name.to_string() }),
        None => match if is_colocated_jj(context)? { None } else { run(context, "rev-parse --short HEAD")? } {
            Some(commit) => (commit.clone(), format!("({commit})")),
            None => return Ok(no_git()),
        },
    };
    let text = if item.raw_value { display } else { format!("{prefix}{display}") };
    let text = match item.max_width.filter(|max_width| *max_width > 0.0) {
        Some(max_width) => truncate(&text, max_width, true),
        None => text,
    };

    let links = item.flag("linkToRepo") || (item.meta("linkToRepo").is_none() && item.flag("linkToGitHub"));
    if !links {
        return Ok(Some(text));
    }
    let Some(url) = run(context, "remote get-url -- origin")? else {
        return Ok(Some(text));
    };
    let Some(remote) = parse_remote(&url)? else {
        return Ok(Some(text));
    };
    let scheme = if trim(&url).to_lowercase().starts_with("http://") { "http" } else { "https" };
    let target = format!("{scheme}://{}/{}/{}/tree/{}", remote.host, remote.owner, remote.repo, encode_path(&reference));
    Ok(Some(hyperlink(&target, &text)))
}

/// The `git-ahead-behind` widget.
pub fn ahead_behind(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    if !is_inside_work_tree(context)? {
        return Ok((!item.hides("no-git")).then(|| "(no git)".to_string()));
    }
    let counts = run(context, "rev-list --left-right --count HEAD...@{upstream}")?.and_then(|output| {
        let parts: Vec<&str> = output.split_whitespace().collect();
        match parts.as_slice() {
            [ahead, behind] if output.split(char::is_whitespace).filter(|part| !part.is_empty()).count() == 2 && !output.starts_with(char::is_whitespace) => {
                Some((parse_int(ahead)?, parse_int(behind)?))
            }
            _ => None,
        }
    });
    let Some((ahead, behind)) = counts else {
        return Ok((!item.hides("no-upstream")).then(|| "(no upstream)".to_string()));
    };
    let ahead_symbol = item.meta("symbolAhead").unwrap_or("\u{2191}");
    let behind_symbol = item.meta("symbolBehind").unwrap_or("\u{2193}");
    if ahead == 0 && behind == 0 {
        let hide_zero = item.meta("hide").is_none() || item.hides("zero");
        if hide_zero {
            return Ok(None);
        }
        return Ok(Some(if item.raw_value { "0,0".to_string() } else { format!("{ahead_symbol}0{behind_symbol}0") }));
    }
    if item.raw_value {
        return Ok(Some(format!("{ahead},{behind}")));
    }
    let mut text = String::new();
    if ahead > 0 {
        text.push_str(&format!("{ahead_symbol}{ahead}"));
    }
    if behind > 0 {
        text.push_str(&format!("{behind_symbol}{behind}"));
    }
    Ok(Some(text))
}

/// The count before `word` in a `git diff --shortstat` line, as in
/// `10 insertions(+)`; zero when the line has none.
fn shortstat_count(stat: &str, word: &str) -> i64 {
    stat.match_indices(word)
        .find_map(|(position, _)| {
            let before = &stat[..position];
            let digits_end = before.trim_end().len();
            if digits_end == before.len() {
                return None;
            }
            let digits_start = before[..digits_end].rfind(|character: char| !character.is_ascii_digit()).map_or(0, |index| index + 1);
            before[digits_start..digits_end].parse().ok()
        })
        .unwrap_or(0)
}

/// The `git-changes` widget: lines added and removed, staged and unstaged.
pub fn changes(item: &Item, context: &Context<'_>) -> Fast<Option<String>> {
    if !is_inside_work_tree(context)? {
        return Ok((!item.hides("no-git")).then(|| "(no git)".to_string()));
    }
    let unstaged = run(context, "diff --shortstat")?.unwrap_or_default();
    let staged = run(context, "diff --cached --shortstat")?.unwrap_or_default();
    let insertions = shortstat_count(&unstaged, "insertion") + shortstat_count(&staged, "insertion");
    let deletions = shortstat_count(&unstaged, "deletion") + shortstat_count(&staged, "deletion");
    if insertions == 0 && deletions == 0 && item.hides("zero") {
        return Ok(None);
    }
    Ok(Some(format!("({}{insertions},{}{deletions})", item.meta("symbolInsertions").unwrap_or("+"), item.meta("symbolDeletions").unwrap_or("-"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(url: &str) -> Option<(String, String, String)> {
        parse_remote(url).unwrap().map(|remote| (remote.host, remote.owner, remote.repo))
    }

    fn triple(host: &str, owner: &str, repo: &str) -> Option<(String, String, String)> {
        Some((host.into(), owner.into(), repo.into()))
    }

    #[test]
    fn remote_urls() {
        assert_eq!(remote("git@github.com:owner/repo.git"), triple("github.com", "owner", "repo"));
        assert_eq!(remote("github.com:group/sub/repo/"), triple("github.com", "group/sub", "repo"));
        assert_eq!(remote("host:path@x/y"), triple("host", "path@x", "y"));
        assert_eq!(remote("https://github.com/Owner/Repo.git"), triple("github.com", "Owner", "Repo"));
        assert_eq!(remote("http://gitea.lan:3000/o/r"), triple("gitea.lan:3000", "o", "r"));
        assert_eq!(remote("https://example.com:443//o//r/"), triple("example.com", "o", "r"));
        assert_eq!(remote("ssh://git@example.com:2222/o/r.git"), triple("example.com", "o", "r"));
        assert_eq!(remote("git://example.com/o/r"), triple("example.com", "o", "r"));
        assert_eq!(remote("https://example.com/only"), None);
        assert_eq!(remote("justaword"), None);
        assert_eq!(remote("host:repo"), None);
        assert_eq!(remote("  "), None);
        for odd in [
            "ftp://example.com/o/r",
            "https://EXAMPLE.com/o/r",
            "https://example.com/o/r?x=1",
            "https://example.com/o/../r",
            "https://example.com:08/o/r",
            "https://us er@example.com/o/r",
            "https:///o/r",
        ] {
            assert!(parse_remote(odd).is_err(), "{odd}");
        }
    }

    #[test]
    fn branch_abbreviation_and_shortstat() {
        assert_eq!(abbreviate_branch("main"), "m");
        assert_eq!(abbreviate_branch("fix/np/story"), "f/n/story");
        assert_eq!(abbreviate_branch("a//b"), "a//b");
        assert_eq!(shortstat_count(" 3 files changed, 10 insertions(+), 2 deletions(-)", "insertion"), 10);
        assert_eq!(shortstat_count(" 1 file changed, 1 deletion(-)", "deletion"), 1);
        assert_eq!(shortstat_count(" 1 file changed, 1 deletion(-)", "insertion"), 0);
        assert_eq!(shortstat_count("insertions", "insertion"), 0);
        assert_eq!(shortstat_count("x insertions", "insertion"), 0);
        assert_eq!(shortstat_count("", "insertion"), 0);
    }
}
