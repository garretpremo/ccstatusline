//! Differential check of the selective transcript parser against the
//! reference one, over real transcripts.
//!
//! Opt-in: set `CCSTATUSLINE_RS_TRANSCRIPTS` to a directory of `.jsonl` files
//! (for example `~/.claude/projects`). Without it the test passes trivially,
//! since it reads private session data that only the owner should point it at.

use std::path::{Path, PathBuf};

use ccstatusline_rust::transcript::{analyze, last_response_ms, Options, Parser};

fn collect(directory: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "jsonl") {
            found.push(path);
        }
    }
}

#[test]
fn selective_parser_agrees_with_the_reference_on_real_transcripts() {
    let Some(root) = std::env::var_os("CCSTATUSLINE_RS_TRANSCRIPTS") else {
        return;
    };
    let mut paths = Vec::new();
    collect(Path::new(&root), &mut paths);
    let (mut compared, mut declined, mut bytes_total) = (0, 0, 0usize);
    for path in &paths {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        bytes_total += bytes.len();
        for options in [Options::default(), Options { session_duration: true, effort: false }] {
            let selective = analyze(&bytes, options, Parser::Selective);
            let reference = analyze(&bytes, options, Parser::Reference);
            match (selective, reference) {
                (Ok(selective), Ok(reference)) => {
                    assert_eq!(selective, reference, "{}", path.display());
                    compared += 1;
                }
                // The reference builds whole documents, so it rejects some lines the selective parser never looks at.
                (Ok(_), Err(_)) | (Err(_), Err(_)) => declined += 1,
                (Err(error), Ok(_)) => panic!("selective parser declined {} where the reference did not: {error}", path.display()),
            }
        }
        last_response_ms(&bytes).ok();
    }
    println!("transcripts={} bytes={bytes_total} compared={compared} declined={declined}", paths.len());
    assert!(compared > 0, "no transcripts compared under {:?}", root);
}
