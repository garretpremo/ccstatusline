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
    filter_overrides: OnceCell<Fast<Option<Vec<String>>>>,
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
                        let output = if command.starts_with("diff") {
                            // A command that re-reads work tree files runs with the repository's own filters off, or not at all.
                            match self.filter_overrides.get_or_init(|| repository_filter_overrides(cwd)).clone()? {
                                Some(overrides) => execute(command, &overrides, cwd),
                                None => None,
                            }
                        } else {
                            execute(command, &[], cwd)
                        };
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
fn run_git(overrides: &[String], arguments: &[&str], cwd: Option<&str>) -> Option<(i32, Vec<u8>)> {
    let mut git = Command::new("git");
    git.args(HARDENING_ARGS).args(overrides).args(arguments).env("GIT_OPTIONAL_LOCKS", "0");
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

/// The `filter.<name>.<key>` settings in `git config -z --show-scope
/// --get-regexp` output, each as its scope, driver name, key and value.
fn filter_entries(output: &str) -> Vec<[&str; 4]> {
    let fields: Vec<&str> = output.split('\0').collect();
    fields
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|pair| !pair[0].is_empty() && !pair[1].is_empty())
        .filter_map(|pair| {
            let (full_key, value) = pair[1].split_once('\n').unwrap_or((pair[1], ""));
            let (name, key) = full_key.strip_prefix("filter.")?.rsplit_once('.')?;
            (!name.is_empty()).then_some([pair[0], name, key, value])
        })
        .collect()
}

/// Whether a filter command is git-crypt's own: the program, quoted or not,
/// then the action the key names and an optional key name. The program must
/// be an absolute path outside the repository, which could otherwise supply it.
fn is_git_crypt_command(key: &str, value: &str, repo_root: &str) -> bool {
    let is_program_character = |character: char| character.is_ascii_alphanumeric() || "_./\\:+@-".contains(character);
    let (program, rest) = match value.strip_prefix('"') {
        Some(quoted) => match quoted.split_once('"') {
            Some((program, rest)) if !program.is_empty() && program.chars().all(|character| is_program_character(character) || character == ' ') => {
                (program, rest)
            }
            _ => return false,
        },
        None => {
            let end = value.find(|character| !is_program_character(character)).unwrap_or(value.len());
            (&value[..end], &value[end..])
        }
    };
    let Some(action) = rest.strip_prefix(' ') else {
        return false;
    };
    let action = match action.split_once(" --key-name ") {
        Some((action, key_name))
            if !key_name.is_empty() && key_name.chars().all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-') =>
        {
            action
        }
        Some(_) => return false,
        None => action,
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let is_absolute = program.starts_with('/')
        || (program.as_bytes().get(1) == Some(&b':') && program.as_bytes()[0].is_ascii_alphabetic() && matches!(program.as_bytes().get(2), Some(b'/' | b'\\')));
    // Inside the repository when the path from its root neither is nor starts with "..".
    let resolved = lexical_resolve("/", program);
    let from_root = if repo_root == "/" {
        resolved.strip_prefix('/')
    } else {
        resolved.strip_prefix(repo_root).and_then(|rest| if rest.is_empty() { Some(rest) } else { rest.strip_prefix('/') })
    };
    let is_inside = from_root.is_some_and(|relative| !relative.starts_with(".."));
    !program.is_empty() && action == key && matches!(key, "clean" | "smudge") && matches!(name, "git-crypt" | "git-crypt.exe") && is_absolute && !is_inside
}

/// The `-c` arguments that turn off every filter driver the repository's own
/// config defines, other than the standard commands of git-lfs and git-crypt.
/// `None` when a driver's name cannot be written in a `-c` argument.
fn filter_override_arguments(entries: &[[&str; 4]], repo_root: &str) -> Option<Vec<String>> {
    let mut names: Vec<&str> = Vec::new();
    for [scope, name, key, value] in entries {
        let is_known = match *key {
            "clean" => *value == "git-lfs clean -- %f",
            "smudge" => *value == "git-lfs smudge -- %f",
            "process" => *value == "git-lfs filter-process",
            _ => continue,
        } || is_git_crypt_command(key, value, repo_root);
        if matches!(*scope, "local" | "worktree") && !is_known && !names.contains(name) {
            names.push(name);
        }
    }
    if names.iter().any(|name| name.contains('=')) {
        return None;
    }
    Some(
        names
            .iter()
            .flat_map(|name| ["clean=", "smudge=", "process=", "required=false"].map(|setting| ["-c".to_string(), format!("filter.{name}.{setting}")]))
            .flatten()
            .collect(),
    )
}

/// The arguments that keep a command which re-reads work tree files from
/// running filter drivers the repository itself configures. `Ok(None)` when
/// they cannot be turned off, and the command must not run.
fn repository_filter_overrides(cwd: Option<&str>) -> Fast<Option<Vec<String>>> {
    let start = match cwd {
        Some(cwd) => lexical_resolve("/", cwd),
        None => std::env::current_dir().ok().and_then(|directory| directory.to_str().map(str::to_string)).unwrap_or_else(|| "/".to_string()),
    };
    if !discover_git_dir(&start).is_some_and(|git_dir| may_define_filters(&git_dir)) {
        return Ok(Some(Vec::new()));
    }
    // The config text mentions filters or includes; ask git what that amounts to.
    let output = match run_git(&[], &["config", "--includes", "--show-scope", "-z", "--get-regexp", "^filter\\."], cwd) {
        // Exit code 1: nothing matches.
        Some((1, _)) => return Ok(Some(Vec::new())),
        Some((0, bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        // A git too old for --show-scope, which the original then asks differently.
        _ => return unsupported("repository filter config is unreadable"),
    };
    let repo_root = Path::new(&start).ancestors().find(|directory| directory.join(".git").exists()).and_then(Path::to_str).unwrap_or(&start).to_string();
    Ok(filter_override_arguments(&filter_entries(&output), &repo_root))
}

fn execute(command: &str, overrides: &[String], cwd: Option<&str>) -> Option<String> {
    let mut words = command.split_whitespace();
    let subcommand = words.next().unwrap_or_default();
    let mut arguments = vec![subcommand];
    if subcommand == "diff" {
        arguments.extend(["--no-ext-diff", "--no-textconv", "--ignore-submodules=dirty"]);
    }
    arguments.extend(words);
    let Some((0, bytes)) = run_git(overrides, &arguments, cwd) else {
        return None;
    };
    // Bytes that are not UTF-8 decode to U+FFFD, as Node decodes them.
    let output = String::from_utf8_lossy(&bytes);
    let output = crate::jstext::trim_end(&output);
    (!output.is_empty()).then(|| output.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repository_filters_are_turned_off_unless_they_are_a_known_tool() {
        let entries = filter_entries(
            "local\0filter.demo.clean\ncat\0global\0filter.lfs.clean\ngit-lfs clean -- %f\0worktree\0filter.a.b.process\nrun\0local\0filter.demo.smudge\ncat\0",
        );
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[2], ["worktree", "a.b", "process", "run"]);
        let overrides = filter_override_arguments(&entries, "/repo").unwrap();
        assert_eq!(overrides.len(), 16);
        assert_eq!(&overrides[..4], ["-c", "filter.demo.clean=", "-c", "filter.demo.smudge="]);
        assert_eq!(overrides[15], "filter.a.b.required=false");
        // Settings that are not commands, a known tool's own commands, and other scopes stay.
        let kept = filter_entries("local\0filter.lfs.required\ntrue\0local\0filter.lfs.clean\ngit-lfs clean -- %f\0local\0filter.clean\ncat\0global\0filter.x.clean\ncat\0\0filter.y.clean\ncat\0");
        assert_eq!(filter_override_arguments(&kept, "/repo").unwrap(), Vec::<String>::new());
        assert_eq!(filter_override_arguments(&filter_entries("local\0filter.a=b.clean\ncat\0"), "/repo"), None);
        assert!(filter_entries("").is_empty());
    }

    #[test]
    fn git_crypt_commands_are_known_only_from_outside_the_repository() {
        assert!(is_git_crypt_command("clean", "/usr/bin/git-crypt clean", "/repo"));
        assert!(is_git_crypt_command("smudge", "\"/opt/my tools/git-crypt\" smudge --key-name team-1", "/repo"));
        assert!(is_git_crypt_command("clean", "C:\\tools\\git-crypt.exe clean", "/repo"));
        for (key, value) in [
            ("clean", "/usr/bin/git-crypt smudge"),
            ("process", "/usr/bin/git-crypt process"),
            ("clean", "git-crypt clean"),
            ("clean", "/repo/bin/git-crypt clean"),
            ("clean", "/repo/../repo/bin/git-crypt clean"),
            ("clean", "/usr/bin/other clean"),
            ("clean", "/usr/bin/git-crypt clean --key-name"),
            ("clean", "/usr/bin/git-crypt clean; rm -rf x"),
            ("clean", "\"/usr/bin/git-crypt clean"),
        ] {
            assert!(!is_git_crypt_command(key, value, "/repo"), "{value}");
        }
        assert!(is_git_crypt_command("clean", "/repo/..tools/git-crypt clean", "/repo"));
        assert!(!is_git_crypt_command("clean", "/usr/bin/git-crypt clean", "/"));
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
        assert_eq!(execute("not-a-git-command", &[], Some("/")), None);
    }
}
