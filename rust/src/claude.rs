//! Where Claude Code keeps its own files.

use std::path::PathBuf;

use crate::env::Env;
use crate::unsupported::{unsupported, Fast};

/// The Claude Code configuration directory: `CLAUDE_CONFIG_DIR` when it names
/// a directory (or nothing yet), else `~/.claude`. Declines for a value the
/// original would first have to normalise.
pub fn config_dir(env: &Env) -> Fast<PathBuf> {
    let Some(configured) = env.var("CLAUDE_CONFIG_DIR") else {
        return Ok(env.home.join(".claude"));
    };
    let path = PathBuf::from(configured);
    let needs_normalising = configured.ends_with('/') || configured.contains("//") || configured.split('/').any(|segment| segment == "." || segment == "..");
    if !path.is_absolute() || needs_normalising {
        return unsupported("CLAUDE_CONFIG_DIR needs normalising");
    }
    // An existing non-directory is ignored in favour of the default.
    Ok(if path.exists() && !path.is_dir() { env.home.join(".claude") } else { path })
}

/// The configuration directory as the original keys its cache files by it:
/// resolved. Declines when resolving would change the path.
pub fn resolved_config_dir(env: &Env) -> Fast<String> {
    match config_dir(env)?.to_str() {
        Some(directory)
            if !directory.contains("//")
                && !(directory.len() > 1 && directory.ends_with('/'))
                && !directory.split('/').any(|segment| segment == "." || segment == "..") =>
        {
            Ok(directory.to_string())
        }
        _ => unsupported("CLAUDE_CONFIG_DIR needs normalising"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_configured_directories() {
        let mut env = Env { home: PathBuf::from("/home/u"), ..Env::default() };
        assert_eq!(config_dir(&env).unwrap(), PathBuf::from("/home/u/.claude"));
        env.vars.insert("CLAUDE_CONFIG_DIR".into(), "/opt/claude-profile".into());
        assert_eq!(config_dir(&env).unwrap(), PathBuf::from("/opt/claude-profile"));
        for odd in ["relative", "/a/../b", "/a/./b", "/a//b", "/a/"] {
            env.vars.insert("CLAUDE_CONFIG_DIR".into(), odd.into());
            assert!(config_dir(&env).is_err(), "{odd}");
        }
        env.vars.insert("CLAUDE_CONFIG_DIR".into(), "/etc/hostname".into());
        assert_eq!(config_dir(&env).unwrap(), PathBuf::from("/home/u/.claude"));
    }
}
