//! The live page behind the Browser tab: a WebKit view that can only reach
//! what `vtcode-browser-policy` allows.
//!
//! Page content is untrusted. Three layers bound it, and a page is shown only
//! when all of them are in place:
//!
//! - [`gate`] decides every navigation, by who asked for it;
//! - [`engine`] sends all traffic through the egress proxy, blocks what WebKit
//!   would send around it, and turns off the features that open connections of
//!   their own;
//! - [`delegate`] refuses downloads, uploads, and device access.
//!
//! [`hands`] gives the agent's input to the page, and [`keys`] says which keys
//! that may be.
//!
//! All WebKit calls live in this module. The view above it sees plain types.

#![expect(
    clippy::multiple_unsafe_ops_per_block,
    reason = "runs of Objective-C calls share one safety argument: live objects, on the main thread"
)]

mod address;
mod delegate;
mod engine;
mod gate;
mod hands;
mod keys;
mod page;
mod page_view;

pub(in crate::desktop) use address::{local_servers, typed_address};
pub(in crate::desktop) use delegate::{LoadFailure, PageEvent};
pub(in crate::desktop) use engine::{Egress, compile_rules};
pub(in crate::desktop) use gate::Refusal;
pub(in crate::desktop) use hands::{FocusedField, PagePoint, PageRect, PointerButton};
pub(in crate::desktop) use keys::{Held, PageKey, click_modifiers};
pub(in crate::desktop) use page::{BrowserPage, CookieStore, PageStatus};
