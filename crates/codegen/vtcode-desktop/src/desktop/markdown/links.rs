//! What a link in agent-written or file-owned Markdown may lead to: a web page
//! or a file in the workspace. Everything else is drawn as plain text.
//!
//! These are string checks only. They run for every link on every draw, and
//! the text is untrusted. Whether a file exists and stays inside the workspace
//! once symlinks are followed is decided when it is read.

use gpui_kit::base::text::Link;
use gpui_kit::{Action, App, ClickEvent, Window};

/// Show a file named by a link. Text views have no view handle, so the click
/// travels to the window's root as an action.
#[derive(Action, Clone, Debug, PartialEq, Eq)]
#[action(namespace = desktop, no_json)]
pub(in crate::desktop) struct OpenFileLink {
    /// Relative to the workspace, or absolute as the author wrote it.
    pub(in crate::desktop) path: String,
    /// 1-based.
    pub(in crate::desktop) line: Option<usize>,
}

/// Show a web page in the browser tab. Sent only while [`WebLinksInApp`] is on.
#[derive(Action, Clone, Debug, PartialEq, Eq)]
#[action(namespace = desktop, no_json)]
pub(in crate::desktop) struct OpenWebLink {
    pub(in crate::desktop) url: String,
}

/// Whether web links open in the browser tab. Text views cannot read the
/// preferences, so the setting reaches them here.
pub(in crate::desktop) struct WebLinksInApp(pub(in crate::desktop) bool);

impl gpui_kit::Global for WebLinksInApp {}

/// Put a code block at the terminal's prompt. It is typed, never run: the text
/// is untrusted, so pressing Return stays with the user.
#[derive(Action, Clone, Debug, PartialEq, Eq)]
#[action(namespace = desktop, no_json)]
pub(in crate::desktop) struct TypeInTerminal {
    pub(in crate::desktop) command: String,
}

/// Fail-closed gate for opening a remote URL in the browser: http(s) with a
/// host and no embedded credentials or control characters. Shared by
/// transcript links and the update changelog viewer.
pub(in crate::desktop) fn external_web_url(raw_url: &str) -> Option<url::Url> {
    if raw_url.chars().any(char::is_control) {
        return None;
    }

    let url = url::Url::parse(raw_url).ok()?;
    let is_web_scheme = matches!(url.scheme(), "http" | "https");
    let has_host = url.host().is_some();
    let has_no_embedded_credentials = url.username().is_empty() && url.password().is_none();

    (is_web_scheme && has_host && has_no_embedded_credentials).then_some(url)
}

/// Draw-time link filter: keep links that lead somewhere, drop the rest to
/// plain text, so nothing looks like a link that refuses to open.
pub(super) fn drawable_link(link: &Link, folder: &str) -> Option<Link> {
    (external_web_url(&link.url).is_some() || file_link(&link.url, folder).is_some()).then(|| link.clone())
}

/// Follow a clicked link, repeating the draw-time gate.
pub(super) fn open_link(raw: &str, folder: &str, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    if event.is_right_click() {
        return;
    }
    if let Some(url) = external_web_url(raw) {
        if cx.try_global::<WebLinksInApp>().is_some_and(|links| links.0) {
            window.dispatch_action(Box::new(OpenWebLink { url: url.into() }), cx);
        } else {
            cx.open_url(url.as_str());
        }
    } else if let Some(link) = file_link(raw, folder) {
        window.dispatch_action(Box::new(link), cx);
    }
}

/// The file a link names, read against `folder` (relative to the workspace,
/// empty for its root). Accepts `path`, `path:12`, `path:12:5`, `path#L12`, and
/// ranges, which open at their first line.
pub(super) fn file_link(raw: &str, folder: &str) -> Option<OpenFileLink> {
    let (target, fragment) = raw
        .split_once('#')
        .map_or((raw, None), |(path, fragment)| (path, Some(fragment)));
    let (target, line) = split_line(target);
    let line = line.or_else(|| fragment.and_then(|fragment| first_line(fragment.strip_prefix('L')?)));
    // A URL with a scheme or a host is not a path, and neither is a query.
    if target.starts_with("//")
        || target.contains(['\\', '?'])
        || url::Url::parse(target) != Err(url::ParseError::RelativeUrlWithoutBase)
    {
        return None;
    }
    let target = percent_decoded(target)?;
    // A bare word is far more often prose than a file.
    if target.chars().any(char::is_control) || target.ends_with('/') || !target.contains(['/', '.']) {
        return None;
    }
    let absolute = target.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    let folder = if absolute { "" } else { folder };
    for part in folder.split('/').chain(target.split('/')) {
        match part {
            "" | "." => {}
            // Climbing out of the workspace is never a workspace file.
            ".." => {
                let _parent = parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let path = parts.join("/");
    Some(OpenFileLink {
        path: if absolute { format!("/{path}") } else { path },
        line,
    })
}

/// Split `:line` or `:line:column` off a path.
fn split_line(target: &str) -> (&str, Option<usize>) {
    let Some((head, last)) = target.rsplit_once(':').and_then(|(head, tail)| Some((head, first_line(tail)?))) else {
        return (target, None);
    };
    match head.rsplit_once(':').and_then(|(path, tail)| Some((path, first_line(tail)?))) {
        Some((path, line)) => (path, Some(line)),
        None => (head, Some(last)),
    }
}

/// The first number of `12` or `12-20`, or of `12-L20` as GitHub writes it.
fn first_line(text: &str) -> Option<usize> {
    let (start, end) = text.split_once('-').map_or((text, None), |(start, end)| (start, Some(end)));
    if let Some(end) = end {
        let _end: usize = end.strip_prefix('L').unwrap_or(end).parse().ok()?;
    }
    start.parse().ok().filter(|line| *line > 0)
}

fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        // A lone percent sign is part of the name.
        match tail
            .get(..2)
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok())
        {
            Some(decoded) => {
                bytes.push(decoded);
                rest = tail.get(2..)?;
            }
            None => bytes.push(byte),
        }
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(raw: &str, folder: &str) -> Option<(String, Option<usize>)> {
        file_link(raw, folder).map(|link| (link.path, link.line))
    }

    #[test]
    fn file_links_carry_a_path_and_a_line() {
        for (raw, path, line) in [
            ("src/main.rs", "src/main.rs", None),
            ("./src/main.rs:12", "src/main.rs", Some(12)),
            ("main.rs:12:5", "main.rs", Some(12)),
            ("src/main.rs:12-20", "src/main.rs", Some(12)),
            ("src/main.rs#L7", "src/main.rs", Some(7)),
            ("src/main.rs#L7-L9", "src/main.rs", Some(7)),
            ("docs/guide.md#setup", "docs/guide.md", None),
            ("my%20notes.md", "my notes.md", None),
            ("100%.md", "100%.md", None),
            ("Makefile.am", "Makefile.am", None),
            ("/work/app/src/main.rs:3", "/work/app/src/main.rs", Some(3)),
        ] {
            assert_eq!(opened(raw, ""), Some((path.to_owned(), line)), "{raw}");
        }
    }

    #[test]
    fn links_in_a_file_start_from_its_folder() {
        assert_eq!(opened("setup.md", "docs/guide"), Some(("docs/guide/setup.md".into(), None)));
        assert_eq!(opened("../../README.md", "docs/guide"), Some(("README.md".into(), None)));
        assert_eq!(opened("../../../README.md", "docs/guide"), None);
        assert_eq!(opened("/etc/hosts", "docs"), Some(("/etc/hosts".into(), None)));
    }

    #[test]
    fn everything_else_is_not_a_file() {
        for raw in [
            "",
            "#heading",
            "word",
            "src/",
            ".",
            "..",
            "../secret.txt",
            "a/../../secret.txt",
            "%2e%2e/secret.txt",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:a@example.test",
            "ftp://example.test/x",
            "//example.test/share.txt",
            "..\\secret.txt",
            "a.md?x=1",
            "a%0Ab.md",
            "a\nb.md",
            "a%00.md",
            "%ff.md",
        ] {
            assert_eq!(opened(raw, ""), None, "{raw:?}");
        }
    }
}
