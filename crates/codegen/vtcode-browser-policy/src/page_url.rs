//! Validated page addresses.

use std::fmt;

use url::Url;
use vtcode_commons::network_guard::is_non_public_host;
use vtcode_commons::validation::is_loopback_url;

/// Why a page address was refused. Messages never repeat the address, which may
/// carry secrets in its path, query, or userinfo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PageUrlError {
    /// Not an absolute URL with a host.
    #[error("the address is not a valid web URL")]
    Invalid,
    /// Neither HTTPS nor loopback HTTP.
    #[error("only HTTPS pages can be opened, or HTTP on this computer")]
    Scheme,
    /// Userinfo before the host.
    #[error("the address must not contain a user name or password")]
    Credentials,
    /// A private, link-local, metadata, or otherwise reserved host.
    #[error("private and local-network addresses cannot be opened")]
    NonPublicHost,
}

/// An address the browser may load as a page: public HTTPS, or HTTP(S) on
/// loopback for local development servers.
#[derive(Clone, PartialEq, Eq)]
pub struct PageUrl {
    url: Url,
    loopback: bool,
}

impl PageUrl {
    /// Validate an absolute address.
    ///
    /// # Errors
    /// Returns the first rule the address breaks.
    pub fn parse(raw: &str) -> Result<Self, PageUrlError> {
        // The parser's own error adds no detail that is safe to show.
        let url = Url::parse(raw).map_err(|_error| PageUrlError::Invalid)?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(PageUrlError::Scheme);
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(PageUrlError::Credentials);
        }
        let host = url.host_str().ok_or(PageUrlError::Invalid)?;
        let loopback = is_loopback_url(&url);
        if !loopback && is_non_public_host(host) {
            return Err(PageUrlError::NonPublicHost);
        }
        if !loopback && url.scheme() != "https" {
            return Err(PageUrlError::Scheme);
        }
        Ok(Self { url, loopback })
    }

    /// The full address. Do not log or persist it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.url.as_str()
    }

    /// The origin that grants and history refer to.
    #[must_use]
    pub fn origin(&self) -> PageOrigin {
        PageOrigin(self.url.origin().ascii_serialization())
    }

    /// Whether the page is served from this computer.
    #[must_use]
    pub fn is_loopback(&self) -> bool {
        self.loopback
    }

    /// Whether this names a part of the page at `page`, so that going there
    /// loads nothing.
    #[must_use]
    pub fn is_part_of(&self, page: &Self) -> bool {
        let whole = |url: &Url| {
            let mut url = url.clone();
            url.set_fragment(None);
            url
        };
        self.url.fragment().is_some() && whole(&self.url) == whole(&page.url)
    }

    /// Whether content on this page may navigate the browser to `target`.
    ///
    /// For a navigation that a frame starts, `self` is the page in that frame,
    /// not the top page. Refuse frames whose address is not a [`PageUrl`].
    ///
    /// A public page must not be able to send requests to a local development
    /// server. Only the user or an approved agent action may open one.
    #[must_use]
    pub fn may_navigate_to(&self, target: &Self) -> bool {
        self.loopback || !target.loopback
    }
}

impl fmt::Debug for PageUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_tuple("PageUrl").field(&self.origin()).finish()
    }
}

/// Exact scheme, host, and port of a [`PageUrl`]. Internationalised names are
/// kept in ASCII form, so look-alike characters are visible in a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PageOrigin(String);

impl PageOrigin {
    /// The serialized origin, such as `https://example.com:8443`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PageOrigin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(raw: &str) -> PageUrl {
        PageUrl::parse(raw).unwrap()
    }

    #[test]
    fn accepts_public_https_and_loopback_only() {
        for (raw, loopback) in [
            ("https://example.com/a?b=c", false),
            ("https://8.8.8.8/", false),
            ("https://example.com:8443/", false),
            ("http://localhost:3000/", true),
            ("https://localhost/", true),
            ("http://127.0.0.1:5173/", true),
            ("http://127.9.9.9/", true),
            ("http://2130706433/", true),
            ("http://[::1]:8080/", true),
        ] {
            assert_eq!(page(raw).is_loopback(), loopback, "{raw}");
        }
    }

    #[test]
    fn refuses_everything_else_with_the_matching_reason() {
        use PageUrlError::{Credentials, Invalid, NonPublicHost, Scheme};
        for (raw, expected) in [
            ("", Invalid),
            ("example.com", Invalid),
            ("/relative", Invalid),
            ("https://", Invalid),
            ("http://example.com/", Scheme),
            ("javascript:alert(1)", Scheme),
            ("data:text/html,x", Scheme),
            ("file:///etc/passwd", Scheme),
            ("blob:https://example.com/1", Scheme),
            ("about:blank", Scheme),
            ("vtcode://open", Scheme),
            ("https://user@example.com/", Credentials),
            ("https://:secret@example.com/", Credentials),
            ("http://localhost:x@127.0.0.1/", Credentials),
            ("https://10.0.0.1/", NonPublicHost),
            ("http://192.168.1.1/", NonPublicHost),
            ("https://169.254.169.254/latest", NonPublicHost),
            ("https://0.0.0.0/", NonPublicHost),
            ("https://[::ffff:127.0.0.1]/", NonPublicHost),
            ("https://[fe80::1]/", NonPublicHost),
            ("https://printer.local/", NonPublicHost),
            ("http://localhost./", NonPublicHost),
            ("http://app.localhost/", NonPublicHost),
        ] {
            assert_eq!(PageUrl::parse(raw).unwrap_err(), expected, "{raw}");
        }
    }

    #[test]
    fn origin_separates_scheme_host_and_port() {
        assert_eq!(page("https://EXAMPLE.com:443/x").origin(), page("https://example.com/y?z").origin());
        let base = page("https://example.com/").origin();
        for other in [
            "https://example.com:8443/",
            "https://www.example.com/",
            "https://example.com./",
        ] {
            assert_ne!(page(other).origin(), base, "{other}");
        }
        assert_ne!(page("http://localhost/").origin(), page("https://localhost/").origin());
        assert_eq!(page("https://\u{430}pple.com/").origin().as_str(), "https://xn--pple-43d.com");
    }

    #[test]
    fn only_loopback_pages_may_navigate_to_loopback() {
        let (public, other, local) = (page("https://a.com/"), page("https://b.com/"), page("http://localhost:3000/"));
        assert!(!public.may_navigate_to(&local));
        assert!(public.may_navigate_to(&other));
        assert!(local.may_navigate_to(&public));
        assert!(local.may_navigate_to(&page("http://127.0.0.1:4000/")));
    }

    #[test]
    fn debug_output_omits_path_and_query() {
        let shown = format!("{:?}", page("https://example.com/reset/MARKER?token=MARKER#MARKER"));
        assert!(shown.contains("https://example.com"), "{shown}");
        assert!(!shown.contains("MARKER"), "{shown}");
    }
}
