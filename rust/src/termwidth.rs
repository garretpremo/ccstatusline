//! Terminal width, found the way the original finds it: an explicit
//! override, the `COLUMNS` Claude Code sets, a cached "no terminal" result,
//! then the terminal of the nearest ancestor process that has one.

use std::path::Path;

use rustix::fs::{open, Mode, OFlags};
use rustix::termios::{isatty, tcgetwinsize};
use serde_json::Value;

use crate::env::Env;
use crate::jsnum::{parse_int, parse_positive_int};
use crate::unsupported::{unsupported, Fast};

const MAX_ANCESTOR_DEPTH: usize = 8;

/// The parent pid out of a `/proc/<pid>/stat` line. The command name sits in
/// parentheses and may hold spaces and parentheses itself, so fields are read
/// after the last `)`.
///
/// ```
/// use ccstatusline_rust::termwidth::parse_ppid_from_stat;
/// assert_eq!(parse_ppid_from_stat("42 (my (odd) cmd) S 7 42 42"), Some(7));
/// assert_eq!(parse_ppid_from_stat("42 cmd S 7"), None);
/// ```
pub fn parse_ppid_from_stat(stat: &str) -> Option<u32> {
    let fields = &stat[stat.rfind(')')? + 1..];
    let ppid = parse_int(fields.split_whitespace().nth(1)?)?;
    u32::try_from(ppid).ok().filter(|ppid| *ppid > 0)
}

/// The terminal device behind one of a process's standard streams.
fn find_tty_device(proc_root: &Path, pid: u32) -> Option<String> {
    (0..3).find_map(|fd| {
        let target = std::fs::read_link(proc_root.join(format!("{pid}/fd/{fd}"))).ok()?;
        let target = target.to_str()?.to_string();
        (target.starts_with("/dev/pts/") || target.starts_with("/dev/tty")).then_some(target)
    })
}

/// Columns of a terminal device, read without adopting it as controlling terminal.
fn width_of_device(device: &str) -> Option<usize> {
    let fd = open(device, OFlags::RDONLY | OFlags::NOCTTY, Mode::empty()).ok()?;
    if !isatty(&fd) {
        return None;
    }
    let columns = usize::from(tcgetwinsize(&fd).ok()?.ws_col);
    (columns > 0).then_some(columns)
}

/// Walks up the process tree from `pid` to the first ancestor with a terminal.
fn probe(proc_root: &Path, mut pid: u32) -> Option<usize> {
    for _ in 0..MAX_ANCESTOR_DEPTH {
        let stat = std::fs::read_to_string(proc_root.join(format!("{pid}/stat"))).ok()?;
        pid = parse_ppid_from_stat(&stat).filter(|ppid| *ppid > 1)?;
        if let Some(width) = find_tty_device(proc_root, pid).and_then(|device| width_of_device(&device)) {
            return Some(width);
        }
    }
    None
}

/// Whether a still-fresh "this session has no terminal" entry is cached.
fn cached_no_terminal(env: &Env, session_id: &str, ttl_seconds: f64) -> bool {
    if ttl_seconds <= 0.0 {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(env.cache_dir().join("terminal-width.json")) else {
        return false;
    };
    let Ok(cache) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if cache.get("version").and_then(Value::as_i64) != Some(1) {
        return false;
    }
    let Some(entry) = cache.get("entries").and_then(|entries| entries.get(session_id)) else {
        return false;
    };
    let (Some(width), Some(created_at)) = (entry.get("width"), entry.get("createdAt").and_then(Value::as_f64)) else {
        return false;
    };
    if !(width.is_null() || width.is_number()) {
        return false;
    }
    let fresh = env.now_ms as f64 - created_at <= ttl_seconds * 1000.0;
    fresh && width.is_null()
}

/// The terminal width in columns, or `None` when the session has no terminal.
/// Declines when the probe finds nothing, since the original then falls back
/// to other tools and records the result.
pub fn terminal_width(env: &Env, session_id: Option<&str>, ttl_seconds: f64) -> Fast<Option<usize>> {
    for name in ["CCSTATUSLINE_WIDTH", "COLUMNS"] {
        if let Some(width) = env.var(name).and_then(parse_positive_int) {
            return Ok(usize::try_from(width).ok());
        }
    }
    if session_id.is_some_and(|id| !id.is_empty() && cached_no_terminal(env, id, ttl_seconds)) {
        return Ok(None);
    }
    match probe(Path::new("/proc"), env.pid) {
        Some(width) => Ok(Some(width)),
        None => unsupported("terminal width probe found nothing"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn env_with(vars: &[(&str, &str)]) -> Env {
        let mut env = Env { home: PathBuf::from("/nonexistent"), now_ms: 10_000, pid: 0, ..Env::default() };
        for (name, value) in vars {
            env.vars.insert((*name).into(), (*value).into());
        }
        env
    }

    #[test]
    fn overrides_win_in_order() {
        assert_eq!(terminal_width(&env_with(&[("CCSTATUSLINE_WIDTH", "90"), ("COLUMNS", "70")]), None, 5.0).unwrap(), Some(90));
        assert_eq!(terminal_width(&env_with(&[("CCSTATUSLINE_WIDTH", "x"), ("COLUMNS", "70")]), None, 5.0).unwrap(), Some(70));
        assert!(terminal_width(&env_with(&[("COLUMNS", "0")]), None, 5.0).is_err());
    }

    #[test]
    fn cached_no_terminal_result_is_honoured_while_fresh() {
        let dir = std::env::temp_dir().join(format!("ccsl-rs-width-{}", std::process::id()));
        let cache = dir.join(".cache/ccstatusline");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(
            cache.join("terminal-width.json"),
            r#"{"version":1,"entries":{"s":{"width":null,"createdAt":8000},"n":{"width":80,"createdAt":8000},"bad":{"width":"x","createdAt":8000}}}"#,
        )
        .unwrap();
        let mut env = env_with(&[]);
        env.home = dir.clone();
        assert_eq!(terminal_width(&env, Some("s"), 5.0).unwrap(), None);
        assert!(!cached_no_terminal(&env, "s", 1.0));
        assert!(!cached_no_terminal(&env, "s", 0.0));
        assert!(!cached_no_terminal(&env, "n", 5.0));
        assert!(!cached_no_terminal(&env, "bad", 5.0));
        assert!(!cached_no_terminal(&env, "missing", 5.0));
        std::fs::write(cache.join("terminal-width.json"), r#"{"version":2,"entries":{}}"#).unwrap();
        assert!(!cached_no_terminal(&env, "s", 5.0));
        std::fs::write(cache.join("terminal-width.json"), "garbage").unwrap();
        assert!(!cached_no_terminal(&env, "s", 5.0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn probe_walks_a_fake_process_tree() {
        let dir = std::env::temp_dir().join(format!("ccsl-rs-proc-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("50/fd")).unwrap();
        std::fs::create_dir_all(dir.join("40/fd")).unwrap();
        std::fs::write(dir.join("50/stat"), "50 (node) S 40 1 1").unwrap();
        std::fs::write(dir.join("40/stat"), "40 (sh) S 1 1 1").unwrap();
        std::os::unix::fs::symlink("/dev/null", dir.join("40/fd/0")).unwrap();
        std::os::unix::fs::symlink("/dev/pts/does-not-exist", dir.join("40/fd/1")).unwrap();
        assert_eq!(find_tty_device(&dir, 40).as_deref(), Some("/dev/pts/does-not-exist"));
        assert_eq!(find_tty_device(&dir, 50), None);
        assert_eq!(probe(&dir, 50), None);
        assert_eq!(probe(&dir, 999), None);
        assert_eq!(width_of_device("/dev/null"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
