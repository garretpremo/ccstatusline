//! Running a `custom-command` widget's shell command the way the original
//! does, and the result cache the two implementations share.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use rustix::process::{kill_process_group, Pid, Signal};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::env::Env;
use crate::jsnum::number_to_string;
use crate::json::{stringify, Object};
use crate::jstext::{trim, utf16_prefix};
use crate::unsupported::{unsupported, Fast};

/// Bytes of output a command may print before it is stopped.
const MAX_STDOUT_BYTES: usize = 1024 * 1024;
/// UTF-16 units of output kept.
const MAX_OUTPUT_UNITS: usize = 16_384;
/// The longest a cached result can be configured to live.
const MAX_CACHE_TTL_MS: f64 = 60_000.0;
/// The longest delay a Node timer takes; anything else fires after 1 ms.
const MAX_TIMER_MS: f64 = 2_147_483_647.0;
/// What a command produced: its trimmed output, or the marker shown instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The command exited with status 0.
    Output(String),
    /// The command failed, timed out or printed too much.
    Failed(String),
}

impl Outcome {
    fn failed(marker: &str) -> Self {
        Self::Failed(marker.to_string())
    }

    fn from_json(result: &Value) -> Option<Self> {
        match result.get("status")?.as_str()? {
            "ok" => Some(Self::Output(result.get("stdout")?.as_str()?.to_string())),
            "failed" => Some(Self::Failed(result.get("marker")?.as_str()?.to_string())),
            _ => None,
        }
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Output(stdout) => json!({"status": "ok", "stdout": stdout}),
            Self::Failed(marker) => json!({"status": "failed", "marker": marker}),
        }
    }
}

/// One run of a custom command.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    /// Shell command line.
    pub command: &'a str,
    /// JSON piped to the command.
    pub input: &'a str,
    /// Milliseconds the command may run; zero or less means no limit.
    pub timeout_ms: f64,
    /// Seconds an earlier result stays reusable; zero runs the command every time.
    pub ttl_seconds: f64,
    /// The Claude Code session, which keeps sessions out of each other's results.
    pub session_id: Option<&'a str>,
    /// The terminal width piped to the command.
    pub terminal_width: Option<usize>,
}

/// Results already obtained in this render, with when each was obtained.
pub type Memory = RefCell<HashMap<String, (Outcome, f64)>>;

/// Node's name for a signal number; it has none for the real-time signals.
fn signal_name(signal: i32) -> Option<&'static str> {
    const NAMES: [&str; 31] = [
        "SIGHUP",
        "SIGINT",
        "SIGQUIT",
        "SIGILL",
        "SIGTRAP",
        "SIGABRT",
        "SIGBUS",
        "SIGFPE",
        "SIGKILL",
        "SIGUSR1",
        "SIGSEGV",
        "SIGUSR2",
        "SIGPIPE",
        "SIGALRM",
        "SIGTERM",
        "SIGSTKFLT",
        "SIGCHLD",
        "SIGCONT",
        "SIGSTOP",
        "SIGTSTP",
        "SIGTTIN",
        "SIGTTOU",
        "SIGURG",
        "SIGXCPU",
        "SIGXFSZ",
        "SIGVTALRM",
        "SIGPROF",
        "SIGWINCH",
        "SIGIO",
        "SIGPWR",
        "SIGSYS",
    ];
    NAMES.get(usize::try_from(signal).ok()?.checked_sub(1)?).copied()
}

/// The marker for how a command ended, or its output when it ended well. A
/// signal Node cannot name reads there as exit status 0.
fn finished(status: ExitStatus, output: &[u8]) -> Fast<Outcome> {
    let marker = match (status.signal().map(signal_name), status.code()) {
        (Some(Some(name)), _) => Some(format!("[Signal: {name}]")),
        (Some(None), _) | (None, Some(0)) => None,
        (None, Some(code)) => Some(format!("[Exit: {code}]")),
        (None, None) => Some("[Error]".to_string()),
    };
    if let Some(marker) = marker {
        return Ok(Outcome::Failed(marker));
    }
    let text = String::from_utf8_lossy(output);
    match utf16_prefix(&text, MAX_OUTPUT_UNITS) {
        Some(kept) => Ok(Outcome::Output(trim(kept).to_string())),
        None => unsupported("command output is cut inside a character"),
    }
}

/// Kills the command and everything it started. Until the shell has become a
/// group leader there is no group yet, and only the process itself to kill.
fn kill(child: &mut Child) {
    if kill_process_group(Pid::from_child(child), Signal::KILL).is_err() {
        let _ = child.kill();
    }
}

enum Chunk {
    Data(Vec<u8>),
    End,
    Failed,
}

/// Runs the command under `/bin/sh` in a session of its own, with the input
/// on its standard input, and waits for it to exit and close its output.
fn execute(request: &Request<'_>) -> Fast<Outcome> {
    // The original backs its own deadline with a process timeout a second
    // longer, which Node rejects unless it is a whole number.
    if request.timeout_ms > 0.0 && (request.timeout_ms + 1000.0).fract() != 0.0 {
        return Ok(Outcome::failed("[Error]"));
    }
    // Node starts the shell as a session leader; the standard library can only
    // do that through a helper program.
    let spawned = Command::new("setsid").args(["/bin/sh", "-c", request.command]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = spawned else {
        return unsupported("setsid cannot be run");
    };
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return unsupported("command pipes are missing");
    };
    // A command need not read its input, so nothing waits on this write.
    let input = request.input.as_bytes().to_vec();
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut buffer = vec![0; 65_536];
        loop {
            let chunk = match stdout.read(&mut buffer) {
                Ok(0) => Chunk::End,
                Ok(count) => Chunk::Data(buffer[..count].to_vec()),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => Chunk::Failed,
            };
            let is_last = !matches!(chunk, Chunk::Data(_));
            if sender.send(chunk).is_err() || is_last {
                break;
            }
        }
    });

    let timer_ms = if (1.0..=MAX_TIMER_MS).contains(&request.timeout_ms) { request.timeout_ms } else { 1.0 };
    let deadline = (request.timeout_ms > 0.0).then(|| Instant::now() + Duration::from_secs_f64(timer_ms / 1000.0));
    let mut output = Vec::new();
    loop {
        let chunk = match deadline {
            Some(deadline) => receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())),
            None => receiver.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match chunk {
            Ok(Chunk::Data(data)) if data.len() <= MAX_STDOUT_BYTES - output.len() => output.extend_from_slice(&data),
            Ok(Chunk::End) => break,
            Ok(Chunk::Data(_) | Chunk::Failed) | Err(RecvTimeoutError::Disconnected) => {
                kill(&mut child);
                return Ok(Outcome::failed("[Error]"));
            }
            // The deadline passed with the output still open: a command that
            // already exited left it to a background process, and keeps its result.
            Err(RecvTimeoutError::Timeout) => {
                return match child.try_wait() {
                    Ok(Some(status)) => finished(status, &output),
                    _ => {
                        kill(&mut child);
                        Ok(Outcome::failed("[Timeout]"))
                    }
                };
            }
        }
    }
    // The output is closed; the command may still be running.
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return finished(status, &output),
            Ok(None) if deadline.is_some_and(|deadline| Instant::now() >= deadline) => {
                kill(&mut child);
                return Ok(Outcome::failed("[Timeout]"));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(1)),
            Err(_) => return Ok(Outcome::failed("[Error]")),
        }
    }
}

fn is_fresh(created_at: f64, ttl_ms: f64, now: f64) -> bool {
    let age = now - created_at;
    (0.0..=ttl_ms).contains(&age)
}

/// The entry's creation time, when it has the shape the original accepts.
fn entry_created_at(entry: &Value) -> Option<f64> {
    Outcome::from_json(entry.get("result")?)?;
    entry.get("createdAt")?.as_f64()
}

fn cache_path(env: &Env, cwd: &str) -> PathBuf {
    let digest = Sha256::digest(cwd.as_bytes());
    let hash: String = digest.iter().take(8).map(|byte| format!("{byte:02x}")).collect();
    env.cache_dir().join("custom-command-cache").join(format!("cmd-{hash}.json"))
}

/// The valid entries of the cache file for this working directory. A file
/// only the original can read declines; a missing or foreign one is empty.
fn read_entries(env: &Env, cwd: &str) -> Fast<Object> {
    let Ok(bytes) = std::fs::read(cache_path(env, cwd)) else {
        return Ok(Object::new());
    };
    let Some(cache) = std::str::from_utf8(&bytes).ok().and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
        return unsupported("custom command cache this port cannot judge");
    };
    let is_ours = cache.get("version").and_then(Value::as_f64) == Some(1.0) && cache.get("cwd").and_then(Value::as_str) == Some(cwd);
    let entries = match cache.get("entries") {
        Some(Value::Object(entries)) if is_ours => entries.clone(),
        Some(Value::Array(_)) if is_ours => return unsupported("custom command cache this port cannot judge"),
        _ => Object::new(),
    };
    Ok(entries.into_iter().filter(|(_, entry)| entry_created_at(entry).is_some()).collect())
}

/// Adds an entry to the cache file, dropping those too old for any lifetime.
/// Best effort: a failed write only costs a later cache miss.
fn write_entry(env: &Env, cwd: &str, key: String, outcome: &Outcome, now: f64) -> Fast<()> {
    let mut entries = read_entries(env, cwd)?;
    entries.retain(|_, entry| entry_created_at(entry).is_some_and(|created_at| is_fresh(created_at, MAX_CACHE_TTL_MS, now)));
    entries.insert(key, json!({"result": outcome.to_json(), "createdAt": now}));
    let path = cache_path(env, cwd);
    let temporary = PathBuf::from(format!("{}.tmp", path.display()));
    let text = stringify(&json!({"version": 1, "cwd": cwd, "entries": entries}));
    // Owner-only: a command prints whatever its author chose to print.
    let written = path
        .parent()
        .map_or(Ok(()), |directory| std::fs::DirBuilder::new().recursive(true).mode(0o700).create(directory))
        .and_then(|()| std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary))
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .and_then(|()| std::fs::rename(&temporary, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    Ok(())
}

/// Runs a custom command, or reuses a result still within its lifetime: one
/// from this render, or one either implementation left in the shared cache.
/// Only a result that belongs to a session reaches the shared cache.
pub fn run(request: &Request<'_>, env: &Env, memory: &Memory) -> Fast<Outcome> {
    let ttl_ms = request.ttl_seconds.clamp(0.0, MAX_CACHE_TTL_MS / 1000.0) * 1000.0;
    if ttl_ms == 0.0 {
        return execute(request);
    }
    let Some(cwd) = std::env::current_dir().ok().and_then(|cwd| cwd.into_os_string().into_string().ok()) else {
        return unsupported("working directory is unreadable");
    };
    let session_id = request.session_id.unwrap_or("");
    let width = request.terminal_width.map(|width| width.to_string()).unwrap_or_default();
    let key = [request.command, &number_to_string(request.timeout_ms), session_id, &width].join("\0");
    let memory_key = format!("{key}\0{cwd}");
    let now = env.clock_ms() as f64;
    if let Some((outcome, _)) = memory.borrow().get(&memory_key).filter(|(_, created_at)| is_fresh(*created_at, ttl_ms, now)) {
        return Ok(outcome.clone());
    }
    let is_shared = !session_id.is_empty();
    if is_shared {
        let cached = read_entries(env, &cwd)?.get(&key).and_then(|entry| Some((Outcome::from_json(entry.get("result")?)?, entry_created_at(entry)?)));
        if let Some((outcome, created_at)) = cached.filter(|(_, created_at)| is_fresh(*created_at, ttl_ms, now)) {
            memory.borrow_mut().insert(memory_key, (outcome.clone(), created_at));
            return Ok(outcome);
        }
    }
    let outcome = execute(request)?;
    // Stamped after the run, so a slow command still gets its whole lifetime.
    let created_at = env.clock_ms() as f64;
    memory.borrow_mut().insert(memory_key, (outcome.clone(), created_at));
    if is_shared {
        write_entry(env, &cwd, key, &outcome, created_at)?;
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str, timeout_ms: f64) -> Request<'_> {
        Request { command, input: "{}", timeout_ms, ttl_seconds: 0.0, session_id: Some("s"), terminal_width: Some(80) }
    }

    fn run_once(command: &str, timeout_ms: f64) -> Outcome {
        run(&request(command, timeout_ms), &Env::default(), &Memory::default()).unwrap()
    }

    #[test]
    fn output_is_trimmed_and_failures_become_markers() {
        assert_eq!(run_once("printf '  hi there \\n'", 5000.0), Outcome::Output("hi there".into()));
        assert_eq!(run_once("cat", 5000.0), Outcome::Output("{}".into()));
        assert_eq!(run_once("echo out; exit 3", 5000.0), Outcome::failed("[Exit: 3]"));
        assert_eq!(run_once("kill -TERM $$", 5000.0), Outcome::failed("[Signal: SIGTERM]"));
        assert_eq!(run_once("no-such-command-here", 5000.0), Outcome::failed("[Exit: 127]"));
        assert_eq!(run_once("head -c 2000000 /dev/zero", 5000.0), Outcome::failed("[Error]"));
    }

    #[test]
    fn deadline_stops_a_running_command_but_not_a_finished_one() {
        assert_eq!(run_once("echo partial; sleep 5", 150.0), Outcome::failed("[Timeout]"));
        assert_eq!(run_once("exec >&-; sleep 5", 150.0), Outcome::failed("[Timeout]"));
        assert_eq!(run_once("echo kept; sleep 5 & exit 0", 300.0), Outcome::Output("kept".into()));
        assert_eq!(run_once("sleep 0.2; echo done", 0.0), Outcome::Output("done".into()));
        assert_eq!(run_once("sleep 5", 3e9), Outcome::failed("[Timeout]"));
        assert_eq!(run_once("echo never", 250.5), Outcome::failed("[Error]"));
    }

    #[test]
    fn results_are_reused_within_their_lifetime_and_shared_through_the_cache_file() {
        let home = std::env::temp_dir().join(format!("ccsl-rs-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let env = Env { home: home.clone(), now_ms: 1_800_000_000_000, clock_is_pinned: true, ..Env::default() };
        let counter = home.join("count");
        std::fs::create_dir_all(&home).unwrap();
        let command = format!("echo x >> {0}; wc -l < {0}", counter.display());
        let cached = Request { ttl_seconds: 30.0, ..request(&command, 5000.0) };
        let memory = Memory::default();
        assert_eq!(run(&cached, &env, &memory).unwrap(), Outcome::Output("1".into()));
        assert_eq!(run(&cached, &env, &memory).unwrap(), Outcome::Output("1".into()));
        assert_eq!(run(&cached, &env, &Memory::default()).unwrap(), Outcome::Output("1".into()));
        let later = Env { now_ms: env.now_ms + 31_000, ..env.clone() };
        assert_eq!(run(&cached, &later, &Memory::default()).unwrap(), Outcome::Output("2".into()));
        let earlier = Env { now_ms: env.now_ms - 1, ..env.clone() };
        assert_eq!(run(&cached, &earlier, &Memory::default()).unwrap(), Outcome::Output("3".into()));
        let no_session = Request { session_id: None, ..cached };
        assert_eq!(run(&no_session, &env, &Memory::default()).unwrap(), Outcome::Output("4".into()));
        assert_eq!(run(&no_session, &env, &Memory::default()).unwrap(), Outcome::Output("5".into()));

        let cwd = std::env::current_dir().unwrap().into_os_string().into_string().unwrap();
        let path = cache_path(&env, &cwd);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(&format!("{{\"version\":1,\"cwd\":{},\"entries\":{{", Value::from(cwd.as_str()))), "{text}");
        assert!(text.ends_with("\\u0000s\\u000080\":{\"result\":{\"status\":\"ok\",\"stdout\":\"3\"},\"createdAt\":1799999999999}}}"), "{text}");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::write(&path, "{broken").unwrap();
        assert!(run(&cached, &env, &Memory::default()).is_err());
        let _ = std::fs::remove_dir_all(&home);
    }
}
