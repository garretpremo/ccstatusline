//! The 5-hour block the current activity falls in, found the way the original
//! finds it when Claude Code reports no reset time: from the timestamps in
//! every recent transcript, with the answer kept in a cache both share.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::claude::{config_dir, resolved_config_dir};
use crate::env::Env;
use crate::json::stringify;
use crate::transcript::activity_timestamps;
use crate::transcript::time::{format_iso_utc_ms, parse_iso_utc_ms};
use crate::unsupported::{unsupported, Fast};
use crate::usage::fingerprint;

/// Length of a block.
pub const BLOCK_MS: i64 = 5 * HOUR_MS;
const HOUR_MS: i64 = 3_600_000;
/// How far back to read transcripts: twice a block, widened while no gap between blocks shows.
const LOOKBACK_HOURS: [i64; 3] = [10, 20, 48];
/// How long a "no block" answer stands before another scan.
const EMPTY_RESULT_TTL_MS: i64 = 60_000;

/// A file's modification time as Node's `stats.mtime` reports it: to the nearest millisecond.
fn modified_ms(path: &Path) -> Option<i64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since_epoch = modified.duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from((since_epoch.as_nanos() + 500_000) / 1_000_000).ok()
}

/// The directory links followed so far, each with where it leads.
type Links = HashMap<PathBuf, PathBuf>;

/// Whether following a directory link would go round in circles: a link
/// above it, already followed, leads to the same place or to one inside the
/// other. Such a tree is still walked once through the link before this stops it.
fn is_recursive(link: &Path, target: &Path, root: &Path, links: &mut Links) -> bool {
    let overlaps = |other: &Path| {
        let (other, target) = (other.as_os_str().as_encoded_bytes(), target.as_os_str().as_encoded_bytes());
        other.starts_with(target) || target.starts_with(other)
    };
    let found = link.ancestors().skip(1).take_while(|parent| *parent != root).any(|parent| links.get(parent).is_some_and(|other| overlaps(other)));
    links.insert(link.to_path_buf(), target.to_path_buf());
    found
}

/// Collects what the pattern `projects/**/*.jsonl` matches once the original's
/// glob library has widened it to `projects/**/*.jsonl/**`: files named
/// `*.jsonl`, and files under directories so named, on a path without hidden
/// entries. Links are followed, and what lies behind one is found under the
/// link's own path. `false` when a matched file cannot be examined, which the
/// original treats as finding no block.
fn collect(directory: &Path, shown_as: &Path, under_match: bool, root: &Path, links: &mut Links, files: &mut Vec<(PathBuf, i64)>) -> bool {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return true;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let shown = shown_as.join(&name);
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let matches = under_match || name.as_encoded_bytes().ends_with(b".jsonl");
        let is_file = if kind.is_symlink() {
            // A link that leads nowhere is passed over.
            let Some(target) = std::fs::canonicalize(entry.path()).ok().filter(|target| target.exists()) else {
                continue;
            };
            if target.is_dir() {
                if !is_recursive(&shown, &target, root, links) && !collect(&target, &shown, matches, root, links, files) {
                    return false;
                }
                continue;
            }
            true
        } else if kind.is_dir() {
            if !collect(&entry.path(), &shown, matches, root, links, files) {
                return false;
            }
            continue;
        } else {
            kind.is_file()
        };
        if is_file && matches {
            match modified_ms(&shown) {
                Some(modified) => files.push((shown, modified)),
                None => return false,
            }
        }
    }
    true
}

/// Finds the start of the block `now` falls in, from the transcripts under the
/// Claude configuration directory.
fn find_block_start(claude_dir: &Path, now: i64) -> Fast<Option<i64>> {
    let mut files = Vec::new();
    let root = claude_dir.join("projects");
    if !collect(&root, &root, false, &root, &mut Links::new(), &mut files) || files.is_empty() {
        return Ok(None);
    }
    files.sort_by_key(|(_, modified)| std::cmp::Reverse(*modified));
    let mut read: Vec<Option<Vec<i64>>> = vec![None; files.len()];
    let mut timestamps: Vec<i64> = Vec::new();
    let mut most_recent = None;
    let mut work_start = None;
    for (position, hours) in LOOKBACK_HOURS.iter().enumerate() {
        let cutoff = now - hours * HOUR_MS;
        timestamps.clear();
        for ((path, modified), read) in files.iter().zip(&mut read) {
            if *modified < cutoff {
                break;
            }
            if read.is_none() {
                *read = Some(match std::fs::read(path) {
                    Ok(bytes) => activity_timestamps(&bytes)?,
                    Err(_) => Vec::new(),
                });
            }
            timestamps.extend(read.iter().flatten());
        }
        if timestamps.is_empty() {
            continue;
        }
        timestamps.sort_unstable_by_key(|timestamp| std::cmp::Reverse(*timestamp));
        if most_recent.is_none() {
            most_recent = Some(timestamps[0]);
            if now - timestamps[0] > BLOCK_MS {
                return Ok(None);
            }
        }
        // Walk back from the latest activity to the first gap as long as a block.
        let is_last = position == LOOKBACK_HOURS.len() - 1;
        let mut found_gap = false;
        work_start = most_recent;
        for pair in timestamps.windows(2) {
            if pair[0] - pair[1] >= BLOCK_MS {
                // Transcripts last written before the cutoff were not read, and
                // could fill the part of this gap before it.
                found_gap = is_last || pair[0] - cutoff >= BLOCK_MS;
                break;
            }
            work_start = Some(pair[1]);
        }
        if found_gap || is_last {
            break;
        }
    }
    let Some(work_start) = work_start else {
        return Ok(None);
    };
    // Lay blocks forward from there, each starting on the hour.
    let mut block: Option<i64> = None;
    let mut blocks = Vec::new();
    for timestamp in timestamps.iter().rev().filter(|timestamp| **timestamp >= work_start) {
        if block.is_none_or(|start| *timestamp > start + BLOCK_MS) {
            let start = timestamp - timestamp.rem_euclid(HOUR_MS);
            block = Some(start);
            blocks.push(start);
        }
    }
    Ok(blocks.into_iter().find(|start| (*start..=start + BLOCK_MS).contains(&now)))
}

/// The start of the current 5-hour block, in milliseconds since the epoch;
/// `None` when there is no recent activity.
pub fn block_start(env: &Env) -> Fast<Option<i64>> {
    let claude_dir = config_dir(env)?;
    let directory = resolved_config_dir(env)?;
    let directory = directory.as_str();
    let path = env.cache_dir().join(format!("block-cache-{}.json", fingerprint(directory)));
    let now = env.clock_ms();
    if let Ok(bytes) = std::fs::read(&path) {
        let Some(cache) = std::str::from_utf8(&bytes).ok().and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
            return unsupported("block cache this port cannot judge");
        };
        if cache.get("configDir").and_then(Value::as_str) == Some(directory) {
            let time = |key: &str| match cache.get(key).and_then(Value::as_str) {
                Some(text) => parse_iso_utc_ms(text).map_or_else(|| unsupported("block cache time in an unexpected form"), |time| Ok(Some(time))),
                None => Ok(None),
            };
            // A start still ahead of now was written before the clock was set back.
            if let Some(start) = time("startTime")?.filter(|start| (*start..=start + BLOCK_MS).contains(&now)) {
                return Ok(Some(start));
            }
            if time("emptyUntil")?.is_some_and(|until| now < until && until <= now + EMPTY_RESULT_TTL_MS) {
                return Ok(None);
            }
        }
    }
    let found = find_block_start(&claude_dir, now)?;
    let (key, time) = match found {
        Some(start) => ("startTime", start),
        None => ("emptyUntil", now + EMPTY_RESULT_TTL_MS),
    };
    let Some(time) = format_iso_utc_ms(time) else {
        return unsupported("block time out of range");
    };
    // Best effort: a failed write only costs another scan.
    let _ = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, stringify(&json!({key: time, "configDir": directory}))));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ms: i64, extra: &str) -> String {
        format!(r#"{{"timestamp":"{}","message":{{"usage":{{"input_tokens":1,"output_tokens":2}}}}{extra}}}"#, format_iso_utc_ms(ms).unwrap())
    }

    #[test]
    fn blocks_start_on_the_hour_after_the_last_long_gap() {
        let home = std::env::temp_dir().join(format!("ccsl-rs-blocks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // The files are written now, so the scan's clock is the real one.
        let now = Env::from_process().now_ms;
        let project = home.join(".claude/projects/p");
        std::fs::create_dir_all(project.join(".hidden")).unwrap();
        std::fs::create_dir_all(project.join("dir.jsonl")).unwrap();
        assert_eq!(find_block_start(&home.join(".claude"), now).unwrap(), None);

        // Activity 9 hours ago, then from 3 hours ago: the block starts on the hour before that.
        let rows = [
            row(now - 9 * HOUR_MS, ""),
            row(now - 100 * 60_000, ""),
            row(now - 1000, r#","isSidechain":true"#),
            row(now - 500, r#","isApiErrorMessage":true"#),
        ];
        std::fs::write(project.join("a.jsonl"), rows.join("\n")).unwrap();
        std::fs::write(project.join("dir.jsonl/inner.txt"), row(now - 3 * HOUR_MS, "")).unwrap();
        std::fs::write(project.join(".hidden/b.jsonl"), row(now - 4 * HOUR_MS, "")).unwrap();
        std::fs::write(project.join("notes.txt"), row(now - 4 * HOUR_MS, "")).unwrap();
        let first = now - 3 * HOUR_MS;
        assert_eq!(find_block_start(&home.join(".claude"), now).unwrap(), Some(first - first.rem_euclid(HOUR_MS)));
        // A link to a directory is followed once; one that leads back up is not followed again.
        let other = home.join("elsewhere");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("c.jsonl"), row(now - 200 * 60_000, "")).unwrap();
        std::os::unix::fs::symlink(&other, project.join("linked")).unwrap();
        std::os::unix::fs::symlink(&project, project.join("loop")).unwrap();
        std::os::unix::fs::symlink(project.join("missing"), project.join("dangling.jsonl")).unwrap();
        let mut files = Vec::new();
        let root = home.join(".claude/projects");
        assert!(collect(&root, &root, false, &root, &mut Links::new(), &mut files));
        let mut found: Vec<String> = files.iter().map(|(path, _)| path.strip_prefix(&root).unwrap().to_str().unwrap().to_string()).collect();
        found.sort();
        assert_eq!(found, ["p/a.jsonl", "p/dir.jsonl/inner.txt", "p/linked/c.jsonl", "p/loop/a.jsonl", "p/loop/dir.jsonl/inner.txt", "p/loop/linked/c.jsonl"]);
        let linked = now - 200 * 60_000;
        assert_eq!(find_block_start(&home.join(".claude"), now).unwrap(), Some(linked - linked.rem_euclid(HOUR_MS)));
        // Nothing within the last block's length: no block.
        assert_eq!(find_block_start(&home.join(".claude"), now + 4 * HOUR_MS).unwrap(), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn cached_answers_are_reused_within_their_lifetime() {
        let home = std::env::temp_dir().join(format!("ccsl-rs-block-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let now = 1_800_000_000_000;
        let env = Env { home: home.clone(), now_ms: now, clock_is_pinned: true, ..Env::default() };
        let directory = home.join(".claude");
        let cache = env.cache_dir().join(format!("block-cache-{}.json", fingerprint(directory.to_str().unwrap())));
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        let write = |key: &str, ms: i64| {
            std::fs::write(&cache, stringify(&json!({key: format_iso_utc_ms(ms).unwrap(), "configDir": directory.to_str().unwrap()}))).unwrap()
        };
        write("startTime", now - HOUR_MS);
        assert_eq!(block_start(&env).unwrap(), Some(now - HOUR_MS));
        write("startTime", now + 1);
        assert_eq!(block_start(&env).unwrap(), None);
        write("startTime", now - BLOCK_MS - 1);
        assert_eq!(block_start(&env).unwrap(), None);
        assert!(std::fs::read_to_string(&cache).unwrap().contains("emptyUntil"));
        std::fs::write(&cache, "{broken").unwrap();
        assert!(block_start(&env).is_err());
        std::fs::write(&cache, r#"{"startTime":"yesterday","configDir":"/elsewhere"}"#).unwrap();
        assert_eq!(block_start(&env).unwrap(), None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
