use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use glob::Pattern;
use ignore::{WalkBuilder, WalkState};

use crate::util;

pub struct SearchOptions<'a> {
    pub keywords: &'a [String],
    pub base_dir: Option<&'a str>,
    pub exclude: Option<&'a str>,
    pub exclude_dirs: &'a [Pattern],
    pub depth: Option<usize>,
}

const SKIP_DIRS: &[&str] = &["node_modules", "__pycache__", "target", "build", "dist"];

pub fn find(options: SearchOptions<'_>) -> Result<Vec<String>> {
    if options.keywords.is_empty() {
        return Ok(Vec::new());
    }
    let root = match options.base_dir {
        Some(dir) => util::resolve_path(dir)?,
        None => dirs::home_dir().context("could not find home directory")?,
    };
    let keywords: Vec<String> = options.keywords.iter().map(util::to_lowercase).collect();
    let exclude = options.exclude.map(ToOwned::to_owned);
    let skip_globs: Vec<Pattern> = options.exclude_dirs.to_vec();
    let skip_dirs: Vec<String> = SKIP_DIRS.iter().map(|name| (*name).to_string()).collect();

    let mut builder = WalkBuilder::new(&root);
    builder
        .hidden(true)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .parents(true)
        .follow_links(false);
    if let Some(depth) = options.depth {
        builder.max_depth(Some(depth));
    }
    builder.filter_entry(move |entry| {
        if entry.depth() == 0 {
            return true;
        }
        if !entry.file_type().is_some_and(|file_type| file_type.is_dir()) {
            return false;
        }
        let name = entry.file_name().to_string_lossy();
        if skip_dirs.iter().any(|skip| skip == name.as_ref()) {
            return false;
        }
        let path = entry.path().to_string_lossy();
        !skip_globs.iter().any(|glob| glob.matches(&path))
    });

    let results = Arc::new(Mutex::new(Vec::new()));
    let results_thread = Arc::clone(&results);
    builder.build_parallel().run(|| {
        let results = Arc::clone(&results_thread);
        let keywords = keywords.clone();
        let exclude = exclude.clone();
        Box::new(move |result| {
            let entry = match result {
                Ok(entry) => entry,
                Err(_) => return WalkState::Continue,
            };
            if entry.depth() == 0 || !entry.file_type().is_some_and(|file_type| file_type.is_dir())
            {
                return WalkState::Continue;
            }
            let Some(path) = entry.path().to_str() else {
                return WalkState::Continue;
            };
            if exclude.as_deref() == Some(path) {
                return WalkState::Continue;
            }
            if matches_keywords(path, &keywords) {
                results.lock().unwrap().push(path.to_string());
            }
            WalkState::Continue
        })
    });

    let mut paths = std::mem::take(&mut *results.lock().unwrap());
    paths.sort_unstable_by(|a, b| {
        let depth_a = Path::new(a).components().count();
        let depth_b = Path::new(b).components().count();
        depth_a.cmp(&depth_b).then_with(|| a.cmp(b))
    });
    paths.dedup();
    Ok(paths)
}

fn matches_keywords(path: &str, keywords: &[String]) -> bool {
    let Some((last, rest)) = keywords.split_last() else {
        return false;
    };
    let components: Vec<String> = Path::new(path)
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(util::to_lowercase(name.to_string_lossy())),
            _ => None,
        })
        .collect();
    if components.last().map(String::as_str) != Some(last.as_str()) {
        return false;
    }
    let mut remaining = components[..components.len() - 1].iter();
    for keyword in rest {
        let mut found = false;
        for component in remaining.by_ref() {
            if component == keyword {
                found = true;
                break;
            }
        }
        if !found {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn matches_exact_components_in_order() {
        let keywords = vec!["projects".to_string(), "fungi".to_string()];
        assert!(matches_keywords("/home/user/Projects/fungi", &keywords));
        assert!(matches_keywords("/home/user/Projects/foo/fungi", &keywords));
        assert!(!matches_keywords("/home/user/Projects/fungi-cv", &keywords));
        assert!(!matches_keywords("/home/user/Projects/fungi/sub", &keywords));
        assert!(!matches_keywords("/home/user/fungi/Projects", &keywords));
        let partial = vec!["proj".to_string(), "fungi".to_string()];
        assert!(!matches_keywords("/home/user/Projects/fungi", &partial));
    }

    #[test]
    fn find_skips_hidden_excluded_too_deep_and_excluded_path() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path();
        fs::create_dir_all(base.join("proj/fungi")).unwrap();
        fs::create_dir_all(base.join("proj/node_modules/fungi")).unwrap();
        fs::create_dir_all(base.join(".hidden/fungi")).unwrap();
        fs::create_dir_all(base.join("proj/fungi/target/fungi")).unwrap();
        fs::create_dir_all(base.join("deep/a/b/c/fungi")).unwrap();

        let keywords = vec!["proj".to_string(), "fungi".to_string()];
        let options = || SearchOptions {
            keywords: &keywords,
            base_dir: base.to_str(),
            exclude: None,
            exclude_dirs: &[],
            depth: Some(4),
        };
        let found = find(options()).unwrap();
        assert_eq!(found, vec![base.join("proj/fungi").to_str().unwrap().to_string()]);

        let exclude_path = base.join("proj/fungi");
        let found = find(SearchOptions { exclude: exclude_path.to_str(), ..options() }).unwrap();
        assert!(found.is_empty());

        let single = vec!["fungi".to_string()];
        let found = find(SearchOptions {
            keywords: &single,
            base_dir: base.to_str(),
            exclude: None,
            exclude_dirs: &[],
            depth: Some(3),
        })
        .unwrap();
        assert!(!found.iter().any(|path| path.contains("deep/a/b/c")));
    }
}
