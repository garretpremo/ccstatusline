//! Finding the repository a directory belongs to, without asking git.

use std::path::{Path, PathBuf};

use crate::env::Env;

/// `path.resolve` for an absolute path or one relative to `base`: joins, then
/// removes `.` segments, repeated slashes and trailing slashes, and steps back
/// over `..` lexically.
///
/// ```
/// use ccstatusline_rust::git::repo::lexical_resolve;
/// assert_eq!(lexical_resolve("/a/b", "../c/./d/"), "/a/c/d");
/// assert_eq!(lexical_resolve("/a/b", "/x//y"), "/x/y");
/// assert_eq!(lexical_resolve("/", ".."), "/");
/// ```
pub fn lexical_resolve(base: &str, target: &str) -> String {
    let joined = if target.starts_with('/') { target.to_string() } else { format!("{base}/{target}") };
    let mut segments: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    format!("/{}", segments.join("/"))
}

/// The git directory of the repository holding `start` (a resolved absolute
/// directory), found by walking up to a `.git` directory or a `.git` file
/// that points at one. The path is spelled the way the original spells it.
pub fn discover_git_dir(start: &str) -> Option<String> {
    let mut current = start.to_string();
    loop {
        let candidate = if current == "/" { "/.git".to_string() } else { format!("{current}/.git") };
        if let Ok(metadata) = std::fs::metadata(&candidate) {
            if metadata.is_dir() {
                return Some(candidate);
            }
            if metadata.is_file() {
                let content = std::fs::read_to_string(&candidate).ok()?;
                let content = content.trim();
                let target = content.get(7..).filter(|_| content.get(..7).is_some_and(|prefix| prefix.eq_ignore_ascii_case("gitdir:")))?.trim_start();
                return (!target.is_empty()).then(|| lexical_resolve(&current, target));
            }
        }
        if current == "/" {
            return None;
        }
        current = match current.rfind('/') {
            Some(0) | None => "/".to_string(),
            Some(slash) => current[..slash].to_string(),
        };
    }
}

/// The directory a search for the repository starts from: `cwd` resolved, or
/// its parent when it is not a directory. `None` when it does not exist.
pub fn start_directory(cwd: &str) -> Option<String> {
    let resolved = lexical_resolve("/", cwd);
    let metadata = std::fs::metadata(&resolved).ok()?;
    if metadata.is_dir() {
        return Some(resolved);
    }
    Some(match resolved.rfind('/') {
        Some(0) | None => "/".to_string(),
        Some(slash) => resolved[..slash].to_string(),
    })
}

/// Whether the repository's own config could define a filter driver, directly
/// or through an include.
pub fn may_define_filters(git_dir: &str) -> bool {
    let read = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
    let git_dir = Path::new(git_dir);
    let common = read(git_dir.join("commondir"));
    let mut directories = vec![git_dir.to_path_buf()];
    if !common.trim().is_empty() {
        directories.push(git_dir.join(common.trim()));
    }
    directories.iter().flat_map(|directory| [read(directory.join("config")), read(directory.join("config.worktree"))]).any(|text| {
        let lowered = text.to_lowercase();
        lowered.contains("filter") || lowered.contains("include")
    })
}

/// Whether git is certain to fail with "not a git repository" in `cwd`: no
/// `.git` or `HEAD` entry in it or above it, and no variable pointing git elsewhere.
pub fn is_definitely_outside_repository(cwd: &str, env: &Env) -> bool {
    if ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"].iter().any(|name| env.vars.contains_key(*name)) {
        return false;
    }
    let Ok(real) = std::fs::canonicalize(cwd) else {
        return false;
    };
    if !real.is_dir() {
        return false;
    }
    !real.ancestors().any(|directory| [".git", "HEAD"].iter().any(|marker| std::fs::symlink_metadata(directory.join(marker)).is_ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> String {
        let directory = std::env::temp_dir().join(format!("ccsl-rs-repo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::canonicalize(directory).unwrap().to_str().unwrap().to_string()
    }

    #[test]
    fn git_dir_discovery_follows_gitfiles() {
        let root = scratch("discover");
        std::fs::create_dir_all(format!("{root}/repo/.git")).unwrap();
        std::fs::create_dir_all(format!("{root}/repo/sub/deep")).unwrap();
        assert_eq!(discover_git_dir(&format!("{root}/repo/sub/deep")), Some(format!("{root}/repo/.git")));
        std::fs::create_dir_all(format!("{root}/tree")).unwrap();
        std::fs::write(format!("{root}/tree/.git"), "GitDir:   ../repo/.git/worktrees/tree\n").unwrap();
        assert_eq!(discover_git_dir(&format!("{root}/tree")), Some(format!("{root}/repo/.git/worktrees/tree")));
        std::fs::write(format!("{root}/tree/.git"), "nonsense").unwrap();
        assert_eq!(discover_git_dir(&format!("{root}/tree")), None);
        std::fs::write(format!("{root}/tree/.git"), "gitdir:").unwrap();
        assert_eq!(discover_git_dir(&format!("{root}/tree")), None);
        assert_eq!(start_directory(&format!("{root}/repo/sub/../sub/deep/")), Some(format!("{root}/repo/sub/deep")));
        assert_eq!(start_directory(&format!("{root}/tree/.git")), Some(format!("{root}/tree")));
        assert_eq!(start_directory(&format!("{root}/missing")), None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn filter_capable_configs_are_detected() {
        let root = scratch("filters");
        let git_dir = format!("{root}/.git");
        std::fs::create_dir_all(&git_dir).unwrap();
        std::fs::write(format!("{git_dir}/config"), "[core]\n\tbare = false\n").unwrap();
        assert!(!may_define_filters(&git_dir));
        std::fs::write(format!("{git_dir}/config.worktree"), "[Filter \"lfs\"]\n").unwrap();
        assert!(may_define_filters(&git_dir));
        std::fs::remove_file(format!("{git_dir}/config.worktree")).unwrap();
        std::fs::create_dir_all(format!("{root}/common")).unwrap();
        std::fs::write(format!("{root}/common/config"), "[include]\n\tpath = x\n").unwrap();
        std::fs::write(format!("{git_dir}/commondir"), "../common\n").unwrap();
        assert!(may_define_filters(&git_dir));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn outside_check_is_conservative() {
        let root = scratch("outside");
        std::fs::create_dir_all(format!("{root}/plain")).unwrap();
        let env = Env::default();
        std::fs::write(format!("{root}/plain/HEAD"), "ref: refs/heads/main").unwrap();
        assert!(!is_definitely_outside_repository(&format!("{root}/plain"), &env));
        assert!(!is_definitely_outside_repository("/nonexistent/dir", &env));
        assert!(!is_definitely_outside_repository(&format!("{root}/plain/HEAD"), &env));
        let mut pointed = Env::default();
        pointed.vars.insert("GIT_DIR".into(), "/x".into());
        assert!(!is_definitely_outside_repository("/", &pointed));
        assert!(is_definitely_outside_repository("/", &env) || Path::new("/.git").exists() || Path::new("/HEAD").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
