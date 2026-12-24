//! Security policy for the VT Code desktop browser.
//!
//! The browser shows live pages that an agent can read, click, and type into,
//! so page content is untrusted. This crate holds the decisions that bound it,
//! without any UI or WebKit code, so each one is testable on its own:
//!
//! - [`PageUrl`] and [`PageOrigin`]: which pages may load.
//! - [`EgressProxy`]: which network addresses page traffic may reach.
//! - [`content_rules`]: the WebKit block rules for traffic that skips the proxy.

mod content_rules;
mod page_url;
mod proxy;

pub use content_rules::content_rules;
pub use page_url::{PageOrigin, PageUrl, PageUrlError};
pub use proxy::EgressProxy;
