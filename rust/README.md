# ccstatusline-rs

A Rust runtime for the status line this repository renders. `ccstatusline-rs` prints, byte for byte, what
ccstatusline 2.2.34 prints for the widgets and options it implements, and runs
the Node original for everything else. Linux only.

## Use

```sh
cargo build --release
# ~/.claude/settings.json
#   "statusLine": { "type": "command", "command": "/path/to/target/release/ccstatusline-rs" }
```

It reads the same `~/.config/ccstatusline/settings.json`, so keep using
`ccstatusline` (which must stay on `PATH`) to edit the configuration.

## What it renders itself

Separators, flex separators, `custom-text` and `custom-command`, plus `model`,
`claude-session-id`, `current-working-dir`, `free-memory`, `thinking-effort`,
`git-branch`, `git-ahead-behind`, `git-changes`, `context-bar`,
`tokens-input`, `tokens-output`, `tokens-cached`, `tokens-total`,
`compaction-counter`, `session-usage`, `weekly-usage`, `reset-timer` and
`session-clock`.

## What it hands to the original

Any other widget type, Powerline mode, gradients, number-format overrides,
non-ASCII text in paths, branch names or labels, a detached `HEAD`, a
repository whose own config defines filter drivers, a stale usage cache (the
original refreshes it), settings older than version 4, and any command-line
argument other than `--config <path>`.

Custom commands run after every other widget has rendered, so a render that
is handed over rarely runs one twice.

## Environment

| Variable | Effect |
|---|---|
| `CCSTATUSLINE_RS_LEGACY` | Program to run as the original (default `ccstatusline`) |
| `CCSTATUSLINE_RS_NO_DELEGATE` | Exit 97 with the reason instead of delegating (tests) |
| `CCSTATUSLINE_RS_NOW_MS`, `CCSTATUSLINE_RS_MEMINFO` | Pin the clock and memory figures (tests) |

## Checking it

```sh
cargo test
npm pack ccstatusline@2.2.34 && mkdir -p legacy-dist && tar xzf ccstatusline-2.2.34.tgz -C legacy-dist
python3 parity/parity.py
python3 bench/bench.py <settings.json> <repo dir> <transcript.jsonl> --binary rust=target/release/ccstatusline-rs
```

The reference is ccstatusline 2.2.34 on Node 24.13 (Unicode 16.0). Text width
depends on that Unicode version: `src/width_tables.rs` and
`tests/data/width.tsv` are generated from the original's own code by
`node tools/gen-width.cjs legacy-dist/package/dist/ccstatusline-*.js src/width_tables.rs tests/data/width.tsv`
(name the bundle that holds `string-width`), and need regenerating when
either changes.
