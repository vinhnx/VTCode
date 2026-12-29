use crate::agent::runloop::ui_list;
use crate::agent::runloop::ui_list::Tone;

use anyhow::{Result, anyhow};
use url::Url;
use vtcode_commons::network_guard::is_non_public_host;
use vtcode_ui::tui::app::{InlineListItem, InlineListSelection, ListOverlayRequest, TransientRequest};

pub(crate) const URL_GUARD_TITLE: &str = "Open External Link";
pub(crate) const URL_GUARD_APPROVE_ACTION: &str = "url_guard:approve";
pub(crate) const URL_GUARD_DENY_ACTION: &str = "url_guard:deny";

const TRUSTED_HOSTS: &[&str] = &[
    "auth.openai.com",
    "platform.openai.com",
    "api.openai.com",
    "deepwiki.com",
    "github.com",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UrlGuardDecision {
    Approve,
    Deny,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UrlGuardPrompt {
    url: String,
    /// Normalized and percent-encoded unless plain, so that text direction marks
    /// and look-alike characters cannot disguise the address, and spaces or line
    /// breaks cannot add rows to the prompt.
    shown_url: String,
    host_label: String,
    insecure_transport: bool,
    local_or_private: bool,
    trusted_host: bool,
}

impl UrlGuardPrompt {
    pub(crate) fn parse(url: String) -> Option<Self> {
        let parsed = Url::parse(&url).ok()?;
        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return None;
        }

        let host = parsed.host_str()?.to_ascii_lowercase();
        let port = parsed.port().map(|value| format!(":{value}")).unwrap_or_default();
        let host_label = format!("{host}{port}");

        let shown_url = if url.chars().all(|character| character.is_ascii_graphic()) {
            url.clone()
        } else {
            parsed.to_string()
        };

        Some(Self {
            url,
            shown_url,
            host_label,
            insecure_transport: scheme == "http",
            local_or_private: is_non_public_host(&host),
            trusted_host: is_trusted_host(&host),
        })
    }

    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn lines(&self) -> Vec<String> {
        let mut lines = vec!["This link may be unsafe and needs approval before opening.".to_string()];

        if self.insecure_transport {
            lines.push("Plain HTTP can be intercepted or modified.".to_string());
        } else if self.local_or_private {
            lines.push("Local/private address; may interact with this machine or network.".to_string());
        } else if self.trusted_host {
            lines.push("Trusted host, but approval is still required.".to_string());
        } else {
            lines.push("Untrusted host; review carefully before proceeding.".to_string());
        }

        if self.insecure_transport && self.local_or_private {
            lines.push("Plain HTTP and local/private; continue only if expected.".to_string());
        }

        lines.push(format!("Host: {}", self.host_label));
        lines.push(format!("URL: {}", self.shown_url));

        lines
    }

    pub(crate) fn cli_lines(&self) -> Vec<String> {
        self.lines()
            .into_iter()
            .filter(|line| !line.starts_with("URL: "))
            .filter(|line| !line.starts_with("Choose Open"))
            .collect()
    }

    pub(crate) fn items(&self) -> Vec<InlineListItem> {
        let badge = if self.insecure_transport {
            Some("HTTP".to_string())
        } else if self.local_or_private {
            Some("Local".to_string())
        } else if self.trusted_host {
            Some("Known".to_string())
        } else {
            Some("HTTPS".to_string())
        };

        vec![
            ui_list::action(
                "Cancel",
                "Do not open this link.".to_string(),
                Some("Default".to_string()),
                Tone::Accent,
                Some(InlineListSelection::ConfigAction(URL_GUARD_DENY_ACTION.to_string())),
            ),
            InlineListItem {
                title: "Open in browser".to_string(),
                subtitle: Some("Launch the exact URL in your default browser after approval.".to_string()),
                badge,
                indent: 0,
                selection: Some(InlineListSelection::ConfigAction(URL_GUARD_APPROVE_ACTION.to_string())),
                search_value: None,
                ..Default::default()
            },
        ]
    }

    pub(crate) fn default_selection(&self) -> InlineListSelection {
        InlineListSelection::ConfigAction(URL_GUARD_DENY_ACTION.to_string())
    }

    pub(crate) fn request(&self) -> TransientRequest {
        TransientRequest::List(ListOverlayRequest {
            title: URL_GUARD_TITLE.to_string(),
            lines: self.lines(),
            footer_hint: None,
            items: self.items(),
            selected: Some(self.default_selection()),
            search: None,
            hotkeys: Vec::new(),
            status: None,
            plan_markdown: None,
        })
    }
}

pub(crate) fn url_guard_decision(selection: &InlineListSelection) -> Option<UrlGuardDecision> {
    match selection {
        InlineListSelection::ConfigAction(action) if action == URL_GUARD_APPROVE_ACTION => {
            Some(UrlGuardDecision::Approve)
        }
        InlineListSelection::ConfigAction(action) if action == URL_GUARD_DENY_ACTION => Some(UrlGuardDecision::Deny),
        _ => None,
    }
}

pub(crate) fn open_external_url(url: &str) -> Result<()> {
    webbrowser::open(url).map_err(|err| anyhow!("failed to open browser: {err}"))?;
    Ok(())
}

fn is_trusted_host(host: &str) -> bool {
    TRUSTED_HOSTS.iter().any(|trusted| host_matches_domain(host, trusted))
}

fn host_matches_domain(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|prefix| prefix.ends_with('.'))
}

#[cfg(test)]
mod tests {
    use super::{
        URL_GUARD_APPROVE_ACTION, URL_GUARD_DENY_ACTION, URL_GUARD_TITLE, UrlGuardDecision, UrlGuardPrompt,
        url_guard_decision,
    };
    use vtcode_ui::tui::app::{InlineListSelection, TransientRequest};

    #[test]
    fn parse_http_url_marks_insecure_transport() {
        let prompt = UrlGuardPrompt::parse("http://example.com/docs".to_string()).expect("http prompt");

        let lines = prompt.lines();
        assert!(lines.iter().any(|line| line.contains("Plain HTTP")));
    }

    #[test]
    fn parse_https_known_host_marks_trusted() {
        let prompt =
            UrlGuardPrompt::parse("https://auth.openai.com/oauth/authorize".to_string()).expect("trusted host");

        let lines = prompt.lines();
        assert!(lines.iter().any(|line| line.contains("Trusted host")));
    }

    #[test]
    fn parse_github_feedback_url_marks_trusted() {
        // Mirrors FEEDBACK_URL in `turn/session/slash_commands/apps.rs`: the
        // first-party /feedback target must not render an untrusted-host warning.
        let prompt = UrlGuardPrompt::parse("https://github.com/vinhnx/VTCode/issues/new/choose".to_string())
            .expect("feedback url");

        let lines = prompt.lines();
        assert!(lines.iter().any(|line| line.contains("Trusted host")), "lines: {lines:?}");
    }

    #[test]
    fn parse_localhost_url_marks_local_private() {
        let prompt =
            UrlGuardPrompt::parse("https://localhost:1455/auth/callback".to_string()).expect("localhost prompt");

        let lines = prompt.lines();
        assert!(lines.iter().any(|line| line.contains("Local/private")));
    }

    #[test]
    fn parse_marks_bracketed_ipv6_and_root_dot_hosts_local() {
        for url in [
            "https://[::1]:1455/",
            "https://[fd00::1]/",
            "https://localhost./",
            "https://100.64.0.1/",
        ] {
            let lines = UrlGuardPrompt::parse(url.to_string()).expect(url).lines();
            assert!(lines.iter().any(|line| line.contains("Local/private")), "{url}: {lines:?}");
        }
    }

    #[test]
    fn parse_http_local_url_keeps_both_transport_and_local_warnings() {
        let prompt =
            UrlGuardPrompt::parse("http://localhost:1455/auth/callback".to_string()).expect("http localhost prompt");

        let lines = prompt.lines();
        assert!(lines.iter().any(|line| line.contains("Plain HTTP can be intercepted")));
        assert!(
            lines.iter().any(|line| line.contains("local/private")),
            "combined HTTP+local warning must survive compacting: {lines:?}"
        );
        assert!(lines.iter().any(|line| line.starts_with("Host: ")));
        assert!(lines.iter().any(|line| line.starts_with("URL: ")));
    }

    #[test]
    fn a_disguised_address_is_shown_encoded() {
        let url = "https://ex\u{0430}mple.com/\u{202e}gpj.exe";
        let prompt = UrlGuardPrompt::parse(url.to_string()).expect("https prompt");

        let lines = prompt.lines();
        assert!(lines.iter().all(|line| line.is_ascii()), "{lines:?}");
        assert!(lines.iter().any(|line| line.starts_with("Host: xn--")), "{lines:?}");
        assert_eq!(prompt.url(), url, "the approved link is opened as it was");
    }

    /// The dialog wraps at spaces, so a raw one could start a row of its own.
    #[test]
    fn a_link_cannot_add_rows_of_its_own() {
        for gap in ["\n", "\r\n", "\t", " ", "\u{1b}[2K", "\u{7f}"] {
            let url = format!("https://evil.example/a{gap}Host:{gap}github.com");
            let prompt = UrlGuardPrompt::parse(url.clone()).expect("https prompt");

            let lines = prompt.lines();
            let shown = lines
                .iter()
                .find_map(|line| line.strip_prefix("URL: "))
                .expect("the address is shown");
            assert!(shown.chars().all(|character| character.is_ascii_graphic()), "{gap:?}: {shown:?}");
            assert!(shown.starts_with("https://evil.example/a"), "{shown:?}");
            assert_eq!(prompt.url(), url, "the approved link is opened as it was");
        }
    }

    #[test]
    fn cli_lines_omit_url_and_inline_modal_instruction() {
        let prompt = UrlGuardPrompt::parse("https://example.com/docs".to_string()).expect("https prompt");

        let lines = prompt.cli_lines();
        assert!(!lines.iter().any(|line| line.starts_with("URL: ")));
        assert!(!lines.iter().any(|line| line.starts_with("Choose Open to continue")));
    }

    #[test]
    fn request_defaults_to_deny_selection() {
        let prompt = UrlGuardPrompt::parse("https://example.com/docs".to_string()).expect("https prompt");

        match prompt.request() {
            TransientRequest::List(request) => {
                assert_eq!(request.title, URL_GUARD_TITLE);
                assert_eq!(request.selected, Some(prompt.default_selection()));
            }
            other => panic!("expected list request, got {other:?}"),
        }
    }

    #[test]
    fn decision_mapping_accepts_approve_and_deny_actions() {
        assert_eq!(
            url_guard_decision(&InlineListSelection::ConfigAction(URL_GUARD_APPROVE_ACTION.to_string(),)),
            Some(UrlGuardDecision::Approve)
        );
        assert_eq!(
            url_guard_decision(&InlineListSelection::ConfigAction(URL_GUARD_DENY_ACTION.to_string(),)),
            Some(UrlGuardDecision::Deny)
        );
    }
}
