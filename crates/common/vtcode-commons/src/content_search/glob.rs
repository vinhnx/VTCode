//! Gitignore-style glob matching for search candidate paths.
//!
//! Patterns match component-wise: a slash-less pattern matches the file
//! name at any depth, otherwise the whole relative path. `**` spans
//! components and `*`/`?` span characters within one component.

use std::path::Path;

/// Whether `relative_path` matches any of the include `globs`.
///
/// An empty list includes everything. Globs follow gitignore-style rules: a
/// pattern without a slash matches the file name at any depth (`*.rs`), while
/// a pattern with a slash matches the whole relative path (`src/**`).
pub(super) fn path_matches_include_globs(relative_path: &Path, globs: &[String]) -> bool {
    if globs.is_empty() {
        return true;
    }
    globs.iter().any(|glob| glob_matches_path(relative_path, glob))
}

/// Lower-cases a list of globs so they can be matched case-insensitively.
pub(super) fn lowercase_globs(globs: &[String]) -> Vec<String> {
    globs.iter().map(|glob| glob.to_ascii_lowercase()).collect()
}

/// Whether `relative_path` matches any of the case-insensitive language
/// globs.
///
/// Both sides are lower-cased — the globs by [`lowercase_globs`], the path by
/// [`lowercase_relative_path`] — so `*.RS` matches `main.rs`.
pub(super) fn path_matches_language_globs(relative_path: &Path, globs: &[String]) -> bool {
    if globs.is_empty() {
        return true;
    }
    let Some(lowered) = lowercase_relative_path(relative_path) else {
        return false;
    };
    let lowered = Path::new(&lowered);
    globs.iter().any(|glob| {
        glob_matches_path(lowered, glob)
            // A language glob is an extension filter, so it must also match
            // the file name when the relative path carries directories.
            || lowered.file_name().is_some_and(|name| glob_matches_path(Path::new(name), glob))
    })
}

/// Lower-cases a relative path so it can be matched case-insensitively.
///
/// The result keeps the directory separators so it can be re-parsed as a
/// path, and it is empty only when the relative path itself is empty.
pub(super) fn lowercase_relative_path(relative_path: &Path) -> Option<String> {
    let mut lowered = String::new();
    for component in relative_path.components() {
        let std::path::Component::Normal(name) = component else {
            return None;
        };
        if !lowered.is_empty() {
            lowered.push('/');
        }
        lowered.push_str(&name.to_string_lossy().to_ascii_lowercase());
    }
    Some(lowered)
}
/// Whether `relative_path` is excluded by any of the exclude `globs`.
///
/// An empty list excludes nothing. Globs follow the same rules as includes, so
/// `**/target/**` excludes a `target` directory at any depth.
pub(super) fn path_matches_exclude_globs(relative_path: &Path, globs: &[String]) -> bool {
    globs.iter().any(|glob| glob_matches_path(relative_path, glob))
}

/// Whether `relative_path` matches a single gitignore-style glob.
///
/// `**` matches any number of path components, `*` matches any run of
/// characters within one component, and `?` matches exactly one character. A
/// pattern without a slash is matched against the file name alone.
pub(super) fn glob_matches_path(relative_path: &Path, glob: &str) -> bool {
    let glob = glob.trim_start_matches('/');
    let pattern_components: Vec<&str> = glob.split('/').collect();
    let path_components: Vec<String> = relative_path
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(name) => name.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();

    if !glob.contains('/') {
        let Some(name) = path_components.last() else {
            return false;
        };
        return match_components(&pattern_components, &[name.as_str()]);
    }

    let path_components: Vec<&str> = path_components.iter().map(String::as_str).collect();
    match_components(&pattern_components, &path_components)
}

/// Matches `pattern` against `path` component by component.
pub(super) fn match_components(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => {
            // `**` matches zero or more components.
            (0..=path.len()).any(|skip| match_components(rest, path.get(skip..).unwrap_or_default()))
        }
        Some((&head, rest)) => match path.split_first() {
            Some((&first, tail)) if component_matches(head, first) => match_components(rest, tail),
            _ => false,
        },
    }
}

/// Whether one path component matches one pattern component.
pub(super) fn component_matches(pattern: &str, component: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let component: Vec<char> = component.chars().collect();
    component_glob_matches(&pattern, &component)
}

/// Matches a single-component glob against a single-component name.
pub(super) fn component_glob_matches(pattern: &[char], component: &[char]) -> bool {
    match pattern.split_first() {
        None => component.is_empty(),
        Some((&'*', rest)) => {
            // `*` matches zero or more characters.
            (0..=component.len()).any(|skip| component_glob_matches(rest, component.get(skip..).unwrap_or_default()))
        }
        Some((&'?', rest)) => match component.split_first() {
            Some((_, tail)) => component_glob_matches(rest, tail),
            None => false,
        },
        Some((&head, rest)) => match component.split_first() {
            Some((&first, tail)) if head == first => component_glob_matches(rest, tail),
            _ => false,
        },
    }
}
