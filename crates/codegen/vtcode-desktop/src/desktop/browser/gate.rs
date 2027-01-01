//! Which navigations the page may make. No WebKit here, so every rule is
//! testable without a window.

use vtcode_browser_policy::{PageUrl, PageUrlError};

/// Why the browser stopped something the page or the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Refusal {
    /// The address breaks a page rule.
    Address(PageUrlError),
    /// A public page tried to open something on this computer.
    LocalFromPublic,
    Download,
    Upload,
}

/// What a navigation would replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The page itself, or a new window, which opens in the same page.
    Page,
    /// A frame inside the page.
    Frame,
}

/// Decides navigations for one page.
#[derive(Debug, Default)]
pub(super) struct NavigationGate {
    /// What the user or the app asked for, until WebKit asks about it.
    opened: Option<PageUrl>,
    /// Allowed but not shown yet. A second request before it is shown is most
    /// likely its redirect, so it must also be allowed from here.
    pending: Option<PageUrl>,
}

impl NavigationGate {
    /// The user asked for `url`, so it needs no permission from the page.
    pub(super) fn open(&mut self, url: PageUrl) {
        self.pending = None;
        self.opened = Some(url);
    }

    /// Whether something is on its way that the page does not show yet.
    pub(super) fn is_pending(&self) -> bool {
        self.opened.is_some() || self.pending.is_some()
    }

    /// A load was shown. If the user asked for another one meanwhile, WebKit
    /// still has to ask about that.
    pub(super) fn shown(&mut self) {
        self.pending = None;
    }

    /// The page shows `address` and loads nothing. WebKit never asks about a
    /// step inside a single-page app, so this uses up what the user asked for.
    pub(super) fn arrived(&mut self, address: &PageUrl) {
        let _asked_for = self.opened.take_if(|opened| opened == address);
    }

    /// The pending load failed or was stopped.
    pub(super) fn settle(&mut self) {
        self.opened = None;
        self.pending = None;
    }

    /// Decide whether content at `source` may load `destination` while the page
    /// shows `shown`.
    pub(super) fn decide(
        &mut self,
        target: Target,
        source: Option<&str>,
        destination: &str,
        shown: Option<&PageUrl>,
    ) -> Result<(), Refusal> {
        // Inline documents stay inside the page that made them.
        if target == Target::Frame && is_inline(destination) {
            return Ok(());
        }
        let destination = PageUrl::parse(destination).map_err(Refusal::Address)?;
        let source = source.and_then(|source| PageUrl::parse(source).ok());
        // An address that is not a page, such as a `data:` frame, gets no more
        // reach than a public page.
        let from_source = source
            .as_ref()
            .map_or(!destination.is_loopback(), |source| source.may_navigate_to(&destination));
        if target == Target::Frame {
            return from_source.then_some(()).ok_or(Refusal::LocalFromPublic);
        }
        // A page's own attempts must not use up what the user asked for.
        let asked_for = self.opened.take_if(|opened| *opened == destination).is_some();
        let from_pending = self
            .pending
            .as_ref()
            .is_none_or(|pending| pending.may_navigate_to(&destination));
        if asked_for || (from_source && from_pending) {
            // Moving inside the page loads nothing, so nothing would settle it.
            let stays = shown.is_some_and(|shown| destination.is_part_of(shown));
            self.pending = (!stays).then_some(destination);
            Ok(())
        } else {
            Err(Refusal::LocalFromPublic)
        }
    }
}

/// Addresses that name content the page already holds.
fn is_inline(address: &str) -> bool {
    ["about:blank", "about:srcdoc", "blob:", "data:"]
        .iter()
        .any(|prefix| address.starts_with(prefix))
}

/// Whether a response is meant to be saved instead of shown.
pub(super) fn is_attachment(content_disposition: Option<&str>) -> bool {
    content_disposition
        .and_then(|value| value.split(';').next())
        .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("attachment"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUBLIC: &str = "https://example.com/";
    const LOCAL: &str = "http://localhost:3000/";
    const OTHER_LOCAL: &str = "http://127.0.0.1:4000/admin";

    fn opened(raw: &str) -> NavigationGate {
        let mut gate = NavigationGate::default();
        gate.open(PageUrl::parse(raw).unwrap());
        gate
    }

    #[test]
    fn a_public_page_cannot_open_this_computer() {
        let mut gate = NavigationGate::default();
        for target in [Target::Page, Target::Frame] {
            assert_eq!(gate.decide(target, Some(PUBLIC), LOCAL, None), Err(Refusal::LocalFromPublic));
            // Sandboxed and inline frames have no address of their own.
            for source in [None, Some(""), Some("about:blank"), Some("data:text/html,x")] {
                assert_eq!(gate.decide(target, source, LOCAL, None), Err(Refusal::LocalFromPublic), "{source:?}");
            }
            assert_eq!(gate.decide(target, Some(PUBLIC), "https://other.example/", None), Ok(()));
        }
    }

    #[test]
    fn the_user_can_open_this_computer_from_any_page() {
        let mut gate = opened(LOCAL);
        assert_eq!(gate.decide(Target::Page, Some(PUBLIC), LOCAL, None), Ok(()));
        // The permission was for that one load.
        gate.settle();
        assert_eq!(gate.decide(Target::Page, Some(PUBLIC), LOCAL, None), Err(Refusal::LocalFromPublic));
    }

    #[test]
    fn a_page_cannot_use_the_permission_for_another_address() {
        let mut gate = opened(LOCAL);
        assert_eq!(gate.decide(Target::Page, Some(PUBLIC), OTHER_LOCAL, None), Err(Refusal::LocalFromPublic));
    }

    /// The page showing is local, but the redirect comes from the public site
    /// the user just opened.
    #[test]
    fn a_public_redirect_cannot_borrow_the_local_page_it_replaces() {
        let mut gate = opened(PUBLIC);
        assert_eq!(gate.decide(Target::Page, Some(LOCAL), PUBLIC, None), Ok(()));
        assert_eq!(gate.decide(Target::Page, Some(LOCAL), OTHER_LOCAL, None), Err(Refusal::LocalFromPublic));
        gate.settle();
        assert_eq!(gate.decide(Target::Page, Some(LOCAL), OTHER_LOCAL, None), Ok(()));
    }

    #[test]
    fn only_frames_may_hold_inline_documents() {
        let mut gate = NavigationGate::default();
        for inline in [
            "about:blank",
            "about:srcdoc",
            "blob:https://example.com/1",
            "data:text/html,x",
        ] {
            assert_eq!(gate.decide(Target::Frame, Some(PUBLIC), inline, None), Ok(()), "{inline}");
            assert!(gate.decide(Target::Page, Some(PUBLIC), inline, None).is_err(), "{inline}");
        }
        for never in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "vtcode://open",
            "http://example.com/",
        ] {
            for target in [Target::Page, Target::Frame] {
                assert_eq!(
                    gate.decide(target, Some(PUBLIC), never, None),
                    Err(Refusal::Address(PageUrlError::Scheme)),
                    "{never}"
                );
            }
        }
    }

    #[test]
    fn a_load_is_pending_until_it_settles() {
        let mut gate = opened(PUBLIC);
        assert!(gate.is_pending());
        gate.decide(Target::Page, None, PUBLIC, None).unwrap();
        assert!(gate.is_pending());
        gate.settle();
        assert!(!gate.is_pending());
        // A frame load does not change what the page shows.
        gate.decide(Target::Frame, Some(PUBLIC), "https://ads.example/", None).unwrap();
        assert!(!gate.is_pending());
    }

    #[test]
    fn moving_inside_the_page_leaves_nothing_pending() {
        let shown = PageUrl::parse("https://example.com/docs?x=1").unwrap();
        let mut gate = NavigationGate::default();
        gate.decide(Target::Page, Some(PUBLIC), "https://example.com/docs?x=1#part", Some(&shown))
            .unwrap();
        assert!(!gate.is_pending());
        for loads in ["https://example.com/docs?x=1", "https://example.com/docs?x=2#part"] {
            gate.decide(Target::Page, Some(PUBLIC), loads, Some(&shown)).unwrap();
            assert!(gate.is_pending(), "{loads}");
            gate.settle();
        }
    }

    /// A hostile page keeps trying to navigate while the user opens another.
    #[test]
    fn a_page_cannot_use_up_what_the_user_asked_for() {
        let mut gate = opened(LOCAL);
        assert_eq!(gate.decide(Target::Page, Some(PUBLIC), OTHER_LOCAL, None), Err(Refusal::LocalFromPublic));
        assert!(gate.is_pending());
        gate.decide(Target::Page, Some(PUBLIC), "https://other.example/", None).unwrap();
        gate.shown();
        assert!(gate.is_pending());
        assert_eq!(gate.decide(Target::Page, Some(PUBLIC), LOCAL, None), Ok(()));
        gate.shown();
        assert!(!gate.is_pending());
    }

    #[test]
    fn a_step_that_webkit_never_asks_about_uses_up_the_permission() {
        let mut gate = opened(LOCAL);
        gate.arrived(&PageUrl::parse(PUBLIC).unwrap());
        assert!(gate.is_pending(), "another page says nothing about it");
        gate.arrived(&PageUrl::parse(LOCAL).unwrap());
        assert!(!gate.is_pending());
        assert_eq!(gate.decide(Target::Page, Some(PUBLIC), LOCAL, None), Err(Refusal::LocalFromPublic));
    }

    #[test]
    fn attachments_are_recognised_by_their_first_word() {
        for value in ["attachment", "Attachment; filename=\"a.txt\"", " attachment ;x"] {
            assert!(is_attachment(Some(value)), "{value}");
        }
        for value in [None, Some("inline"), Some("inline; filename=attachment"), Some("")] {
            assert!(!is_attachment(value), "{value:?}");
        }
    }
}
