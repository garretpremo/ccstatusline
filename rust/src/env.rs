//! Everything a render reads from the process around it, gathered once so
//! tests can supply their own.

use std::collections::HashMap;
use std::path::PathBuf;

/// The process environment a render depends on.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// The user's home directory.
    pub home: PathBuf,
    /// Current time in milliseconds since the Unix epoch.
    pub now_ms: i64,
    /// Environment variables.
    pub vars: HashMap<String, String>,
    /// This process's id, where the terminal-width probe starts.
    pub pid: u32,
    /// Whether `now_ms` was pinned rather than read from the system clock.
    pub clock_is_pinned: bool,
}

fn system_clock_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

impl Env {
    /// Reads the real process environment. `CCSTATUSLINE_RS_NOW_MS` pins the
    /// clock, which the parity harness uses to render at a fixed instant.
    pub fn from_process() -> Self {
        let vars: HashMap<String, String> = std::env::vars().collect();
        let pinned: Option<i64> = vars.get("CCSTATUSLINE_RS_NOW_MS").and_then(|value| value.parse().ok());
        let home = vars.get("HOME").map(PathBuf::from).unwrap_or_default();
        Self { home, now_ms: pinned.unwrap_or_else(system_clock_ms), vars, pid: std::process::id(), clock_is_pinned: pinned.is_some() }
    }

    /// The time right now: the pinned instant, or the system clock, which has
    /// moved on since the render began.
    pub fn clock_ms(&self) -> i64 {
        if self.clock_is_pinned {
            self.now_ms
        } else {
            system_clock_ms()
        }
    }

    /// A non-empty environment variable.
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str).filter(|value| !value.is_empty())
    }

    /// `~/.cache/ccstatusline`, shared with the Node original.
    pub fn cache_dir(&self) -> PathBuf {
        self.home.join(".cache").join("ccstatusline")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_variables_read_as_unset() {
        let mut env = Env { home: PathBuf::from("/home/u"), ..Env::default() };
        env.vars.insert("COLUMNS".into(), String::new());
        env.vars.insert("HOME".into(), "/home/u".into());
        assert_eq!(env.var("COLUMNS"), None);
        assert_eq!(env.var("HOME"), Some("/home/u"));
        assert_eq!(env.cache_dir(), PathBuf::from("/home/u/.cache/ccstatusline"));
    }

    #[test]
    fn process_environment_has_a_clock() {
        let env = Env::from_process();
        assert!(env.now_ms > 0 && env.clock_ms() >= env.now_ms && !env.clock_is_pinned);
        let pinned = Env { now_ms: 42, clock_is_pinned: true, ..Env::default() };
        assert_eq!(pinned.clock_ms(), 42);
    }
}
