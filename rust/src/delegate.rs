//! Handing a render to the Node original.

use std::ffi::OsString;
use std::io::Write;
use std::process::{Command, Stdio};

/// Set on the child so a misconfigured "original" that points back at this
/// binary cannot loop.
pub const GUARD_VARIABLE: &str = "CCSTATUSLINE_RS_DELEGATED";
/// Overrides the program run as the original (default: `ccstatusline` on `PATH`).
pub const LEGACY_VARIABLE: &str = "CCSTATUSLINE_RS_LEGACY";

/// Runs the original with the same arguments and input, passing its output
/// through, and returns its exit code. `input` is `None` when standard input
/// is a terminal, which the original uses to open its configuration screen.
pub fn run_original(arguments: &[OsString], input: Option<&[u8]>) -> i32 {
    if std::env::var_os(GUARD_VARIABLE).is_some() {
        eprintln!("ccstatusline-rs: the original ccstatusline resolves back to this binary");
        return 1;
    }
    let program = std::env::var_os(LEGACY_VARIABLE).unwrap_or_else(|| OsString::from("ccstatusline"));
    let mut command = Command::new(program);
    command.args(arguments).env(GUARD_VARIABLE, "1");
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let Ok(mut child) = command.spawn() else {
        eprintln!("ccstatusline-rs: could not run the original ccstatusline");
        return 1;
    };
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // The original may exit without reading; a broken pipe is not an error here.
        let _ = stdin.write_all(input);
    }
    child.wait().ok().and_then(|status| status.code()).unwrap_or(1)
}
