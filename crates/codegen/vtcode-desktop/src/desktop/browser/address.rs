//! Addresses people type and programs print. No WebKit here.

use vtcode_browser_policy::{PageUrl, PageUrlError};

/// Longest tail of a program's output searched for a server address.
const SEARCHED_OUTPUT: usize = 16 * 1024;

/// Read what a person typed as an address. A bare name gets HTTPS, or HTTP when
/// it names this computer.
///
/// # Errors
/// Returns the page rule the address breaks.
pub(in crate::desktop) fn typed_address(text: &str) -> Result<PageUrl, PageUrlError> {
    let text = text.trim();
    if text.contains("://") {
        return match text.strip_prefix("http://") {
            // People still type and paste plain HTTP links to public sites.
            Some(rest) => PageUrl::parse(text).or_else(|error| match error {
                PageUrlError::Scheme => PageUrl::parse(&format!("https://{rest}")),
                other => Err(other),
            }),
            None => PageUrl::parse(text),
        };
    }
    match PageUrl::parse(&format!("http://{text}")) {
        Ok(local) => Ok(local),
        Err(_) => PageUrl::parse(&format!("https://{text}")),
    }
}

/// Addresses on this computer that `output` mentions, newest first, one per
/// server.
pub(in crate::desktop) fn local_servers(output: &str) -> Vec<PageUrl> {
    let start = output.len().saturating_sub(SEARCHED_OUTPUT);
    let start = (start..=output.len())
        .find(|index| output.is_char_boundary(*index))
        .unwrap_or_default();
    let mut found: Vec<PageUrl> = Vec::new();
    let words = output
        .get(start..)
        .unwrap_or_default()
        .rsplit(|character: char| character.is_whitespace() || matches!(character, '"' | '\'' | '<' | '>' | '(' | ')'));
    for word in words {
        let Some(at) = word.find("http://").or_else(|| word.find("https://")) else {
            continue;
        };
        // Programs color the port and end sentences with the address.
        let address = word
            .get(at..)
            .unwrap_or_default()
            .split('\u{1b}')
            .next()
            .unwrap_or_default()
            .trim_end_matches(['.', ',', ';']);
        if let Ok(url) = PageUrl::parse(address)
            && url.is_loopback()
            && !found.iter().any(|known| known.origin() == url.origin())
        {
            found.push(url);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_name_gets_the_scheme_it_needs() {
        for (typed, opened) in [
            ("example.com", "https://example.com/"),
            ("  example.com/a?b=c ", "https://example.com/a?b=c"),
            ("example.com:8443", "https://example.com:8443/"),
            ("http://example.com/a", "https://example.com/a"),
            ("localhost:3000", "http://localhost:3000/"),
            ("127.0.0.1:5173/x", "http://127.0.0.1:5173/x"),
            ("https://localhost:3000", "https://localhost:3000/"),
        ] {
            assert_eq!(typed_address(typed).unwrap().as_str(), opened, "{typed}");
        }
    }

    #[test]
    fn typing_opens_nothing_the_policy_refuses() {
        for typed in [
            "",
            "two words",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,x",
            "192.168.1.1",
            "http://169.254.169.254/latest",
            "user:secret@example.com",
        ] {
            assert!(typed_address(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn servers_come_from_what_a_command_printed() {
        let output = "see https://example.com\n Local: http://localhost:3000/\n\
             Listening on http://127.0.0.1:8080.\nLAN http://192.168.1.4:3000/\nagain http://localhost:3000/app";
        let found = local_servers(output);
        let found: Vec<&str> = found.iter().map(PageUrl::as_str).collect();
        assert_eq!(found, ["http://localhost:3000/app", "http://127.0.0.1:8080/"]);
        assert!(local_servers("").is_empty());
        // Cut inside a character must not panic.
        let long = format!("{}http://localhost:1/", "\u{e9}".repeat(SEARCHED_OUTPUT));
        assert_eq!(local_servers(&long).len(), 1);
    }
}
