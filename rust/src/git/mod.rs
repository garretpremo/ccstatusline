//! Running git the way the original does: hardened against repository-supplied
//! code, bounded in time, reduced to trimmed output or nothing, and reusing
//! the short-lived cache both implementations share.

pub mod cache;
pub mod repo;

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::env::Env;
use crate::status::Status;
use crate::unsupported::{unsupported, Fast};
use cache::{Entry, Repository};
use repo::{discover_git_dir, is_definitely_outside_repository, lexical_resolve, may_define_filters};

const HARDENING_ARGS: [&str; 4] = ["-c", "core.fsmonitor=", "-c", "safe.bareRepository=explicit"];
const TIMEOUT: Duration = Duration::from_secs(5);

/// Git queries for one render, each made at most once. Results that had to be
/// computed are written to the shared cache when the value is dropped.
#[derive(Debug, Default)]
pub struct Git {
    results: RefCell<HashMap<String, Option<String>>>,
    filters_checked: OnceCell<Fast<()>>,
    repository: OnceCell<Option<Repository>>,
    cached: OnceCell<HashMap<String, Entry>>,
    computed: RefCell<Vec<(String, Entry)>>,
    inside_jj: OnceCell<bool>,
}

/// The directory git runs in: the first non-blank of the payload's `cwd`,
/// `workspace.current_dir` and `workspace.project_dir`.
pub fn resolve_cwd(status: &Status) -> Option<&str> {
    let workspace = status.section("workspace");
    let from_workspace = |key: &str| workspace.and_then(|workspace| workspace.get(key)).and_then(serde_json::Value::as_str);
    [status.raw_text("cwd"), from_workspace("current_dir"), from_workspace("project_dir")]
        .into_iter()
        .flatten()
        .find(|candidate| !crate::jstext::trim(candidate).is_empty())
}

impl Git {
    /// Runs `git <command>` in the session's directory and returns its trimmed
    /// output; `None` when git fails, prints nothing, or takes too long. A
    /// result cached within `ttl_seconds` for an unchanged repository is reused.
    pub fn run(&self, command: &str, status: &Status, env: &Env, ttl_seconds: f64) -> Fast<Option<String>> {
        if let Some(known) = self.results.borrow().get(command) {
            return Ok(known.clone());
        }
        let cwd = resolve_cwd(status);
        if cwd.is_some_and(|cwd| !Path::new(cwd).is_absolute()) {
            return unsupported("relative working directory");
        }
        let repository = self.repository.get_or_init(|| cwd.and_then(|cwd| cache::repository(cwd, env))).as_ref();
        let result = match (repository, cwd) {
            (None, Some(cwd)) if is_definitely_outside_repository(cwd, env) => None,
            _ => {
                let cached = repository.and_then(|repository| {
                    self.cached.get_or_init(|| cache::read(repository)).get(command).filter(|entry| cache::is_fresh(entry, repository, ttl_seconds, env.now_ms))
                });
                match cached {
                    Some(entry) => entry.output.clone(),
                    None => {
                        if command.starts_with("diff") {
                            self.filters_checked.get_or_init(|| check_no_repository_filters(cwd)).clone()?;
                        }
                        let output = execute(command, cwd)?;
                        if let Some(repository) = repository {
                            let entry = Entry {
                                output: output.clone(),
                                created_at_ms: env.clock_ms() as f64,
                                head_mtime_ms: repository.head_mtime_ms,
                                index_mtime_ms: repository.index_mtime_ms,
                            };
                            self.computed.borrow_mut().push((command.to_string(), entry));
                        }
                        output
                    }
                }
            }
        };
        self.results.borrow_mut().insert(command.to_string(), result.clone());
        Ok(result)
    }
}

impl Git {
    /// Whether `jj root` finds a Jujutsu workspace from the session's directory.
    pub fn is_inside_jj(&self, status: &Status) -> bool {
        *self.inside_jj.get_or_init(|| {
            // Its own colors would override the widget's.
            let mut jj = Command::new("jj");
            jj.args(["--color=never", "root"]);
            run_bounded(jj, resolve_cwd(status)).is_some_and(|(code, bytes)| code == 0 && !crate::jstext::trim_end(&String::from_utf8_lossy(&bytes)).is_empty())
        })
    }
}

impl Drop for Git {
    fn drop(&mut self) {
        let computed = self.computed.borrow();
        if let (Some(Some(repository)), false) = (self.repository.get(), computed.is_empty()) {
            cache::write(repository, &computed);
        }
    }
}

/// Runs git with the hardening options and returns its exit code and output;
/// `None` when it cannot be started, is killed by a signal or runs too long.
fn run_git(arguments: &[&str], cwd: Option<&str>) -> Option<(i32, Vec<u8>)> {
    let mut git = Command::new("git");
    git.args(HARDENING_ARGS).args(arguments).env("GIT_OPTIONAL_LOCKS", "0");
    run_bounded(git, cwd)
}

/// Runs a program in `cwd` and returns its exit code and output; `None` when
/// it cannot be started, is killed by a signal or runs too long.
fn run_bounded(mut program: Command, cwd: Option<&str>) -> Option<(i32, Vec<u8>)> {
    program.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    if let Some(cwd) = cwd {
        program.current_dir(cwd);
    }
    let mut child = program.spawn().ok()?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < TIMEOUT => std::thread::sleep(Duration::from_micros(200)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut bytes = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_end(&mut bytes);
    }
    Some((status.code()?, bytes))
}

/// Whether `git config -z --show-scope --get-regexp` output lists a filter
/// command (`clean`, `smudge` or `process`) set by the repository itself.
fn lists_repository_filter(output: &str) -> bool {
    let fields: Vec<&str> = output.split('\0').collect();
    fields.chunks(2).any(|pair| {
        let [scope, key_value] = pair else {
            return false;
        };
        let key = key_value.split('\n').next().unwrap_or_default();
        let is_command = key
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
            .is_some_and(|(name, key)| !name.is_empty() && matches!(key, "clean" | "smudge" | "process"));
        matches!(*scope, "local" | "worktree") && is_command
    })
}

/// Checks that a command which re-reads work tree files can run as it is: the
/// repository's own config defines no filter driver. The original switches
/// such drivers off (except a few known tools'); this port declines instead.
fn check_no_repository_filters(cwd: Option<&str>) -> Fast<()> {
    let start = match cwd {
        Some(cwd) => lexical_resolve("/", cwd),
        None => std::env::current_dir().ok().and_then(|directory| directory.to_str().map(str::to_string)).unwrap_or_else(|| "/".to_string()),
    };
    if !discover_git_dir(&start).is_some_and(|git_dir| may_define_filters(&git_dir)) {
        return Ok(());
    }
    // The config text mentions filters or includes; ask git what that amounts to.
    match run_git(&["config", "--includes", "--show-scope", "-z", "--get-regexp", "^filter\\."], cwd) {
        // Exit code 1: nothing matches.
        Some((1, _)) => Ok(()),
        Some((0, bytes)) => match String::from_utf8(bytes) {
            Ok(output) if !lists_repository_filter(&output) => Ok(()),
            _ => unsupported("repository config defines filter drivers"),
        },
        _ => unsupported("repository filter config is unreadable"),
    }
}

fn execute(command: &str, cwd: Option<&str>) -> Fast<Option<String>> {
    let mut words = command.split_whitespace();
    let subcommand = words.next().unwrap_or_default();
    let mut arguments = vec![subcommand];
    if subcommand == "diff" {
        arguments.extend(["--no-ext-diff", "--no-textconv", "--ignore-submodules=dirty"]);
    }
    arguments.extend(words);
    let Some((0, bytes)) = run_git(&arguments, cwd) else {
        return Ok(None);
    };
    // Bytes that are not UTF-8 decode to U+FFFD, as Node decodes them.
    let output = String::from_utf8_lossy(&bytes);
    let output = crate::jstext::trim_end(&output);
    Ok((!output.is_empty()).then(|| output.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_filters_are_recognised_in_config_output() {
        assert!(lists_repository_filter("local\0filter.demo.clean\ncat\0"));
        assert!(lists_repository_filter("global\0filter.lfs.clean\ngit-lfs clean -- %f\0worktree\0filter.x.process\nrun\0"));
        assert!(!lists_repository_filter("global\0filter.lfs.clean\ngit-lfs clean -- %f\0"));
        assert!(!lists_repository_filter("local\0filter.lfs.required\ntrue\0"));
        assert!(!lists_repository_filter("local\0filter.clean\ncat\0"));
        assert!(!lists_repository_filter(""));
    }

    #[test]
    fn commands_run_once_and_failures_are_empty() {
        let status = Status::parse(r#"{"cwd":"/"}"#).unwrap();
        let git = Git::default();
        let env = Env::default();
        assert_eq!(git.run("rev-parse --is-inside-work-tree", &status, &env, 5.0).unwrap(), None);
        assert_eq!(git.results.borrow().len(), 1);
        assert_eq!(git.run("rev-parse --is-inside-work-tree", &status, &env, 5.0).unwrap(), None);
        let relative = Status::parse(r#"{"cwd":"relative"}"#).unwrap();
        assert!(Git::default().run("rev-parse HEAD", &relative, &env, 5.0).is_err());
        let blank = Status::parse(r#"{"cwd":"  ","workspace":{"current_dir":"","project_dir":"/srv"}}"#).unwrap();
        assert_eq!(resolve_cwd(&blank), Some("/srv"));
        assert_eq!(resolve_cwd(&Status::parse("{}").unwrap()), None);
        assert_eq!(execute("not-a-git-command", Some("/")).unwrap(), None);
    }
}
