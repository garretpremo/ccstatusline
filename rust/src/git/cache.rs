//! The git output cache the original keeps between renders, in its format:
//! one JSON file per repository and working directory, each entry stamped
//! with the time it was made and the modification times of `HEAD` and the
//! index, which invalidate it as soon as the repository changes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::repo::{discover_git_dir, start_directory};
use crate::env::Env;

/// Where a repository's cache lives and what its entries must match.
#[derive(Debug, Clone, PartialEq)]
pub struct Repository {
    /// The working directory, as the payload spelled it.
    pub cwd: String,
    /// The cache file.
    pub cache_path: PathBuf,
    /// Modification time of `HEAD`, in milliseconds.
    pub head_mtime_ms: Option<f64>,
    /// Modification time of the index.
    pub index_mtime_ms: Option<f64>,
}

/// One cached git result.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Trimmed output, or `None` for a failed or silent command.
    pub output: Option<String>,
    /// When the command finished, in milliseconds since the epoch.
    pub created_at_ms: f64,
    /// `HEAD`'s modification time when the command ran.
    pub head_mtime_ms: Option<f64>,
    /// The index's modification time when the command ran.
    pub index_mtime_ms: Option<f64>,
}

/// A file's modification time the way Node reports `mtimeMs`.
fn mtime_ms(path: &Path) -> Option<f64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    let since_epoch = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since_epoch.as_secs() as f64 * 1e3 + f64::from(since_epoch.subsec_nanos()) / 1e6)
}

/// The repository `cwd` belongs to, when one is found by looking for `.git`.
pub fn repository(cwd: &str, env: &Env) -> Option<Repository> {
    let git_dir = discover_git_dir(&start_directory(cwd)?)?;
    let digest = Sha256::digest(format!("{git_dir}\0{cwd}").as_bytes());
    let hash: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    Some(Repository {
        cwd: cwd.to_string(),
        cache_path: env.cache_dir().join("git-cache").join(format!("git-{hash}.json")),
        head_mtime_ms: mtime_ms(&Path::new(&git_dir).join("HEAD")),
        index_mtime_ms: mtime_ms(&Path::new(&git_dir).join("index")),
    })
}

fn parse_entry(value: &Value) -> Option<Entry> {
    let object = value.as_object()?;
    let optional_number = |key: &str| match object.get(key)? {
        Value::Null => Some(None),
        value => value.as_f64().map(Some),
    };
    let output = match object.get("output")? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        _ => return None,
    };
    Some(Entry {
        output,
        created_at_ms: object.get("createdAt")?.as_f64()?,
        head_mtime_ms: optional_number("headMtimeMs")?,
        index_mtime_ms: optional_number("indexMtimeMs")?,
    })
}

/// The valid entries of the repository's cache file, when it was written for
/// the same working directory.
fn read_file(repository: &Repository) -> Map<String, Value> {
    let parsed = std::fs::read_to_string(&repository.cache_path).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let Some(Value::Object(mut root)) = parsed else {
        return Map::new();
    };
    let matches = root.get("version").and_then(Value::as_i64) == Some(1) && root.get("cwd").and_then(Value::as_str) == Some(repository.cwd.as_str());
    match root.remove("entries") {
        Some(Value::Object(entries)) if matches => entries.into_iter().filter(|(_, value)| parse_entry(value).is_some()).collect(),
        _ => Map::new(),
    }
}

/// The cached entries for a repository, by command.
pub fn read(repository: &Repository) -> HashMap<String, Entry> {
    read_file(repository).iter().filter_map(|(command, value)| Some((command.clone(), parse_entry(value)?))).collect()
}

/// Whether an entry still stands: the repository has not changed since, and
/// the entry is within the cache lifetime (`0` means it never expires).
pub fn is_fresh(entry: &Entry, repository: &Repository, ttl_seconds: f64, now_ms: i64) -> bool {
    let ttl_ms = ttl_seconds.clamp(0.0, 60.0) * 1000.0;
    entry.head_mtime_ms == repository.head_mtime_ms
        && entry.index_mtime_ms == repository.index_mtime_ms
        && (ttl_ms == 0.0 || now_ms as f64 - entry.created_at_ms <= ttl_ms)
}

/// Adds entries to the repository's cache file. Best effort: a failed write
/// only costs a later cache miss.
pub fn write(repository: &Repository, entries: &[(String, Entry)]) {
    let mut all = read_file(repository);
    for (command, entry) in entries {
        all.insert(
            command.clone(),
            json!({"output": entry.output, "createdAt": entry.created_at_ms, "headMtimeMs": entry.head_mtime_ms, "indexMtimeMs": entry.index_mtime_ms}),
        );
    }
    let cache = json!({"version": 1, "cwd": repository.cwd, "entries": all});
    let temporary = PathBuf::from(format!("{}.tmp", repository.cache_path.display()));
    let written = repository
        .cache_path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temporary, cache.to_string()))
        .and_then(|()| std::fs::rename(&temporary, &repository.cache_path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> (PathBuf, Env, Repository) {
        let root = std::env::temp_dir().join(format!("ccsl-rs-gitcache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("repo/.git")).unwrap();
        std::fs::write(root.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let env = Env { home: root.join("home"), ..Env::default() };
        let repository = repository(root.join("repo").to_str().unwrap(), &env).unwrap();
        (root, env, repository)
    }

    #[test]
    fn entries_round_trip_and_expire() {
        let (root, env, repository) = fixture("roundtrip");
        assert!(repository.head_mtime_ms.is_some() && repository.index_mtime_ms.is_none());
        assert!(repository.cache_path.starts_with(env.cache_dir().join("git-cache")));
        assert!(read(&repository).is_empty());
        let entry = Entry { output: Some("true".into()), created_at_ms: 10_000.0, head_mtime_ms: repository.head_mtime_ms, index_mtime_ms: None };
        let failed = Entry { output: None, ..entry.clone() };
        write(&repository, &[("rev-parse --is-inside-work-tree".into(), entry.clone())]);
        write(&repository, &[("symbolic-ref HEAD".into(), failed.clone())]);
        let entries = read(&repository);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries["rev-parse --is-inside-work-tree"], entry);
        assert_eq!(entries["symbolic-ref HEAD"], failed);

        assert!(is_fresh(&entry, &repository, 5.0, 15_000));
        assert!(!is_fresh(&entry, &repository, 5.0, 15_001));
        assert!(is_fresh(&entry, &repository, 0.0, 99_999_999));
        assert!(is_fresh(&entry, &repository, 600.0, 70_000) && !is_fresh(&entry, &repository, 600.0, 70_001));
        let moved = Entry { head_mtime_ms: Some(1.0), ..entry.clone() };
        assert!(!is_fresh(&moved, &repository, 0.0, 10_000));

        let elsewhere = Repository { cwd: "/somewhere/else".into(), ..repository.clone() };
        assert!(read(&elsewhere).is_empty());
        std::fs::write(&repository.cache_path, r#"{"version":1,"cwd":"x","entries":5}"#).unwrap();
        assert!(read(&repository).is_empty());
        std::fs::write(&repository.cache_path, "garbage").unwrap();
        assert!(read(&repository).is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn malformed_entries_are_dropped() {
        let (root, _, repository) = fixture("malformed");
        std::fs::create_dir_all(repository.cache_path.parent().unwrap()).unwrap();
        let cwd = &repository.cwd;
        std::fs::write(&repository.cache_path, format!(r#"{{"version":1,"cwd":"{cwd}","entries":{{"ok":{{"output":null,"createdAt":1,"headMtimeMs":null,"indexMtimeMs":2.5}},"bad-output":{{"output":5,"createdAt":1,"headMtimeMs":null,"indexMtimeMs":null}},"no-time":{{"output":"x","headMtimeMs":null,"indexMtimeMs":null}},"bad-mtime":{{"output":"x","createdAt":1,"headMtimeMs":"y","indexMtimeMs":null}},"not-object":7}}}}"#)).unwrap();
        let entries = read(&repository);
        assert_eq!(entries.keys().collect::<Vec<_>>(), vec!["ok"]);
        assert_eq!(entries["ok"].index_mtime_ms, Some(2.5));
        assert_eq!(super::repository("/nonexistent/place", &Env::default()), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
