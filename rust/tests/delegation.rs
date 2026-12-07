//! The binary end to end: rendering on the fast path, and handing anything it
//! declines to the original with the same arguments, input and exit code.

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const BINARY: &str = env!("CARGO_BIN_EXE_ccstatusline-rs");

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str, settings: &str) -> Self {
        let root = std::env::temp_dir().join(format!("ccsl-rs-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".config/ccstatusline")).unwrap();
        std::fs::write(root.join(".config/ccstatusline/settings.json"), settings).unwrap();
        let original = root.join("original.sh");
        std::fs::write(&original, "#!/bin/sh\nprintf 'ORIGINAL args=[%s] stdin=[%s]' \"$*\" \"$(cat)\"\nexit 7\n").unwrap();
        std::fs::set_permissions(&original, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { root }
    }

    fn run(&self, arguments: &[&str], input: &str, extra_env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(BINARY);
        command.args(arguments).env_clear().env("HOME", &self.root).env("PATH", std::env::var("PATH").unwrap()).env("CCSTATUSLINE_WIDTH", "40");
        command.env("CCSTATUSLINE_RS_LEGACY", self.root.join("original.sh")).envs(extra_env.iter().copied());
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const SIMPLE: &str = r#"{"version":4,"lines":[[{"id":"1","type":"custom-text","customText":"hello","color":"cyan"}]]}"#;

#[test]
fn renders_on_the_fast_path() {
    let fixture = Fixture::new("fast", SIMPLE);
    let output = fixture.run(&[], r#"{"session_id":"s"}"#, &[]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "\x1b[0m\x1b[38;5;30mhello\x1b[39m\n");
    let configured = fixture.root.join(".config/ccstatusline/settings.json");
    let with_flag = fixture.run(&["--config", configured.to_str().unwrap()], r#"{"session_id":"s"}"#, &[]);
    assert_eq!(with_flag.status.code(), Some(0));
    assert!(String::from_utf8(with_flag.stdout).unwrap().contains("hello"));
}

#[test]
fn handed_over_renders_are_noted_when_a_log_is_named() {
    let fixture = Fixture::new("log", r#"{"version":4,"lines":[[{"id":"1","type":"jj-bookmarks"}]]}"#);
    let log = fixture.root.join("declines.log");
    for _ in 0..2 {
        let output = fixture.run(&[], r#"{"session_id":"s"}"#, &[("CCSTATUSLINE_RS_DECLINE_LOG", log.to_str().unwrap())]);
        assert_eq!(output.status.code(), Some(7));
    }
    let noted = std::fs::read_to_string(&log).unwrap();
    assert_eq!(noted.lines().count(), 2);
    assert!(
        noted.lines().all(|line| line.split_once('\t').is_some_and(|(seconds, reason)| seconds.parse::<u64>().is_ok() && reason == "widget type jj-bookmarks")),
        "{noted}"
    );
    assert_eq!(std::fs::metadata(&log).unwrap().permissions().mode() & 0o777, 0o600);
    // A render on the fast path notes nothing.
    let fast = Fixture::new("log-fast", SIMPLE);
    let fast_log = fast.root.join("declines.log");
    fast.run(&[], r#"{"session_id":"s"}"#, &[("CCSTATUSLINE_RS_DECLINE_LOG", fast_log.to_str().unwrap())]);
    assert!(!fast_log.exists());
}

#[test]
fn declined_renders_go_to_the_original_unchanged() {
    let fixture = Fixture::new("delegate", r#"{"version":4,"lines":[[{"id":"1","type":"jj-bookmarks"}]]}"#);
    let payload = r#"{"session_id":"s","cwd":"/tmp"}"#;
    let output = fixture.run(&[], payload, &[]);
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), format!("ORIGINAL args=[] stdin=[{payload}]"));

    for (arguments, input) in
        [(vec!["--version"], ""), (vec!["--hook"], "{}"), (vec![], ""), (vec![], "not json"), (vec![], "\u{feff}{}"), (vec!["--config"], "{}")]
    {
        let output = fixture.run(&arguments, input, &[]);
        assert_eq!(output.status.code(), Some(7), "{arguments:?} {input:?}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), format!("ORIGINAL args=[{}] stdin=[{input}]", arguments.join(" ")));
    }
}

#[test]
fn harness_mode_reports_the_reason_instead() {
    let fixture = Fixture::new("declined", SIMPLE);
    let output = fixture.run(&["--version"], "{}", &[("CCSTATUSLINE_RS_NO_DELEGATE", "1")]);
    assert_eq!(output.status.code(), Some(97));
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "declined: command-line arguments\n");
    assert!(output.stdout.is_empty());
}

#[test]
fn a_missing_or_looping_original_fails_cleanly() {
    let fixture = Fixture::new("broken", SIMPLE);
    let missing = fixture.run(&["--version"], "{}", &[("CCSTATUSLINE_RS_LEGACY", "/nonexistent/ccstatusline")]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8(missing.stderr).unwrap().contains("could not run the original"));
    let looping = fixture.run(&["--version"], "{}", &[("CCSTATUSLINE_RS_DELEGATED", "1")]);
    assert_eq!(looping.status.code(), Some(1));
    assert!(String::from_utf8(looping.stderr).unwrap().contains("resolves back to this binary"));
    assert!(looping.stdout.is_empty());
}

#[test]
fn settings_problems_are_left_to_the_original() {
    for (name, settings) in
        [("old", r#"{"version":3,"lines":[[]]}"#), ("broken", "{nope"), ("powerline", r#"{"version":4,"lines":[[]],"powerline":{"enabled":true}}"#)]
    {
        let fixture = Fixture::new(name, settings);
        assert_eq!(fixture.run(&[], "{}", &[]).status.code(), Some(7), "{name}");
    }
    let fixture = Fixture::new("no-settings", SIMPLE);
    std::fs::remove_file(fixture.root.join(".config/ccstatusline/settings.json")).unwrap();
    assert_eq!(fixture.run(&[], "{}", &[]).status.code(), Some(7));
    let no_home = Command::new(BINARY)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .env("CCSTATUSLINE_RS_NO_DELEGATE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    no_home.stdin.as_ref().unwrap().write_all(b"{}").unwrap();
    assert_eq!(no_home.wait_with_output().unwrap().status.code(), Some(97));
}
