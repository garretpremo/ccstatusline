//! `ccstatusline-rs`: renders the Claude Code status line, running the Node
//! `ccstatusline` instead whenever the fast path declines.

#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;

use ccstatusline_rust::delegate::run_original;
use ccstatusline_rust::env::Env;

/// Exit code used instead of delegating when `CCSTATUSLINE_RS_NO_DELEGATE` is
/// set, so the parity harness can tell a declined render from a wrong one.
const DECLINED_EXIT_CODE: u8 = 97;

/// Notes why a render was handed over, in the file `CCSTATUSLINE_RS_DECLINE_LOG`
/// names: one line of seconds since the epoch, a tab and the reason.
fn log_decline(reason: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    let Some(path) = std::env::var_os("CCSTATUSLINE_RS_DECLINE_LOG") else {
        return;
    };
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
    if let Ok(mut log) = std::fs::OpenOptions::new().append(true).create(true).mode(0o600).open(path) {
        let _ = writeln!(log, "{seconds}\t{reason}");
    }
}

fn exit_code(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if std::io::stdin().is_terminal() {
        return exit_code(run_original(&arguments, None));
    }
    let mut input = Vec::new();
    if std::io::stdin().read_to_end(&mut input).is_err() {
        return exit_code(run_original(&arguments, Some(&input)));
    }

    let rendered = std::panic::catch_unwind(|| {
        let text = std::str::from_utf8(&input).map_err(|_| "input is not UTF-8".to_string())?;
        let arguments: Option<Vec<String>> = arguments.iter().map(|argument| argument.to_str().map(str::to_string)).collect();
        let arguments = arguments.ok_or_else(|| "arguments are not UTF-8".to_string())?;
        ccstatusline_rust::render(&arguments, text, &Env::from_process()).map_err(|declined| declined.0)
    });
    let reason = match rendered {
        Ok(Ok(output)) => {
            let mut stdout = std::io::stdout().lock();
            let written = stdout.write_all(output.as_bytes()).and_then(|()| stdout.flush());
            return if written.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Ok(Err(reason)) => reason,
        Err(_) => "internal error".to_string(),
    };
    if std::env::var_os("CCSTATUSLINE_RS_NO_DELEGATE").is_some() {
        eprintln!("declined: {reason}");
        return ExitCode::from(DECLINED_EXIT_CODE);
    }
    log_decline(&reason);
    exit_code(run_original(&arguments, Some(&input)))
}
