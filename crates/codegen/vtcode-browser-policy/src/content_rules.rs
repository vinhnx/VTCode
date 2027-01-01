//! WebKit content rules for requests that never reach the egress proxy.

use serde_json::json;

/// Requests blocked on every page unless [`LOOPBACK`] exempts them. WebKit
/// connects to loopback, link-local, and some IPv6 literals directly even when
/// a proxy is configured, so each of those is listed by its canonical spelling.
const BLOCKED: &[&str] = &[
    // Plaintext to anywhere, and WebSockets without TLS.
    "^http://",
    "^ws://",
    // Userinfo would hide the host from every filter below.
    "^[a-z]+://[^/]*@",
    "^[a-z]+://localhost\\.?[:/]",
    "^[a-z]+://[^/]*\\.localhost\\.?[:/]",
    "^[a-z]+://127\\.[0-9]+\\.[0-9]+\\.[0-9]+[:/]",
    "^[a-z]+://169\\.254\\.[0-9]+\\.[0-9]+[:/]",
    "^[a-z]+://0\\.[0-9]+\\.[0-9]+\\.[0-9]+[:/]",
    // Every IPv6 literal outside global unicast (`2000::/3`).
    "^[a-z]+://\\[[^23]",
];

/// Loopback URLs. The port may only contain digits, so userinfo such as
/// `http://localhost:x@example.com/` cannot pass as loopback.
const LOOPBACK: &[&str] = &[
    "^[a-z]+://localhost:?[0-9]*/",
    "^[a-z]+://127\\.[0-9]+\\.[0-9]+\\.[0-9]+:?[0-9]*/",
    "^[a-z]+://\\[::1\\]:?[0-9]*/",
];

/// The rule list source for `WKContentRuleListStore`.
///
/// Everything in [`BLOCKED`] stays blocked, except that a loopback page may
/// reach loopback. Metadata and other link-local addresses are never exempt.
///
/// Frames get no exemption, even local ones: `if-top-url` tests the top page,
/// not the frame that sends the request, so third-party content embedded in a
/// local page would otherwise reach local services.
#[must_use]
pub fn content_rules() -> String {
    let block = BLOCKED
        .iter()
        .map(|filter| json!({ "trigger": { "url-filter": filter }, "action": { "type": "block" } }));
    let exempt = LOOPBACK.iter().map(|filter| {
        json!({
            "trigger": { "url-filter": filter, "if-top-url": LOOPBACK, "load-context": ["top-frame"] },
            "action": { "type": "ignore-previous-rules" },
        })
    });
    // Order matters: an exemption only cancels rules listed before it.
    serde_json::Value::Array(block.chain(exempt).collect()).to_string()
}

#[cfg(test)]
mod tests {
    use regex::RegexBuilder;
    use serde_json::Value;

    use super::*;
    use crate::PageUrl;

    #[derive(Clone, Copy)]
    enum Frame {
        Top,
        Child,
    }

    /// Evaluate the generated list the way WebKit does: in order, with
    /// case-insensitive filters and `ignore-previous-rules` clearing a block.
    fn blocked_in(frame: Frame, top: &str, request: &str) -> bool {
        let matches = |filter: &Value, url: &str| {
            RegexBuilder::new(filter.as_str().unwrap())
                .case_insensitive(true)
                .build()
                .unwrap()
                .is_match(url)
        };
        let context = match frame {
            Frame::Top => "top-frame",
            Frame::Child => "child-frame",
        };
        let rules: Vec<Value> = serde_json::from_str(&content_rules()).unwrap();
        rules.iter().fold(false, |blocked, rule| {
            let trigger = &rule["trigger"];
            let applies = matches(&trigger["url-filter"], request)
                && trigger["load-context"]
                    .as_array()
                    .is_none_or(|contexts| contexts.iter().any(|c| c == context))
                && trigger["if-top-url"]
                    .as_array()
                    .is_none_or(|tops| tops.iter().any(|filter| matches(filter, top)));
            match rule["action"]["type"].as_str().unwrap() {
                "block" if applies => true,
                "ignore-previous-rules" if applies => false,
                _ => blocked,
            }
        })
    }

    fn blocked(top: &str, request: &str) -> bool {
        blocked_in(Frame::Top, top, request)
    }

    const PUBLIC: &str = "https://example.com/";
    const LOCAL: &str = "http://localhost:3000/";

    #[test]
    fn public_pages_cannot_reach_loopback_or_plaintext() {
        for request in [
            "http://localhost:3000/",
            "https://localhost/",
            "https://localhost.:8080/",
            "https://app.localhost/",
            "https://127.0.0.1:8080/",
            "https://127.9.9.9/",
            "wss://127.0.0.1/",
            "ws://localhost:3000/",
            "https://[::1]/",
            "https://[::ffff:7f00:1]/",
            "http://example.com/",
            "https://x@127.0.0.1:8080/",
            "https://x@localhost/",
            "wss://x:y@[::1]/",
            "https://x@169.254.169.254/",
        ] {
            assert!(blocked(PUBLIC, request), "{request}");
        }
        for request in [
            "https://example.com/a",
            "wss://example.com/",
            "https://localhost-docs.example/",
            "https://localhost.example.com/",
            "https://example.com/@user",
            "https://1.2.3.4/",
        ] {
            assert!(!blocked(PUBLIC, request), "{request}");
        }
    }

    #[test]
    fn loopback_pages_reach_loopback_but_never_metadata() {
        for request in [
            "http://localhost:4000/api",
            "ws://127.0.0.1:3000/hmr",
            "http://[::1]:8080/",
            LOCAL,
        ] {
            assert!(!blocked(LOCAL, request), "{request}");
        }
        assert!(!blocked(LOCAL, "https://cdn.example.com/lib.js"));
        for request in [
            "http://169.254.169.254/latest",
            "https://169.254.169.254/",
            "http://0.0.0.0:3000/",
            "http://[fe80::1]/",
            "http://[::ffff:a9fe:a9fe]/",
            "http://example.com/",
            "http://127.0.0.1.example.com/",
            "http://localhost:x@example.com/",
        ] {
            assert!(blocked(LOCAL, request), "{request}");
        }
    }

    /// A frame inside a local page may hold third-party content, which must not
    /// inherit the local page's reach.
    #[test]
    fn frames_inside_a_loopback_page_cannot_reach_loopback() {
        assert!(blocked_in(Frame::Child, LOCAL, "http://localhost:4000/delete"));
        assert!(!blocked_in(Frame::Child, LOCAL, "https://example.com/"));
    }

    #[test]
    fn a_page_cannot_pose_as_loopback() {
        for top in [
            "https://localhost:x@evil.example/",
            "https://localhost.evil.example/",
            "https://127.0.0.1.evil.example/",
        ] {
            assert!(blocked(top, "http://localhost:3000/"), "{top}");
        }
    }

    /// Every page the URL policy accepts must load under the rules, and every
    /// loopback page must be recognised as one.
    #[test]
    fn rules_agree_with_the_page_url_policy() {
        for raw in [
            "http://localhost:3000/",
            "https://localhost/",
            "http://127.0.0.1/",
            "http://2130706433:9/",
            "http://[::1]:1/",
            "https://example.com/",
            "https://127.example.com/",
            "https://0.3.example.com/",
            "https://169.254.example.com/",
            "https://[2606:4700::1111]/",
        ] {
            let page = PageUrl::parse(raw).unwrap();
            assert!(!blocked(page.as_str(), page.as_str()), "{raw}");
            assert_eq!(!blocked(page.as_str(), "http://localhost:3000/"), page.is_loopback(), "{raw}");
        }
    }
}
