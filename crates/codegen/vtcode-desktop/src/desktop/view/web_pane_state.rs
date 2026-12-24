//! Retained state for the Browser tab: one live page, kept while the tab is
//! open and gone when it closes.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, NativeView, Subscription, Task, Window,
};
use vtcode_browser_policy::{PageUrl, PageUrlError};

use super::DesktopView;
use super::web_control::WebControl;
use super::web_float::{FloatBounds, FloatCorner};
use crate::desktop::browser::{BrowserPage, CookieStore, LoadFailure, PageStatus, Refusal};

/// How long the user wants to stay signed in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum KeepCookies {
    #[default]
    UntilQuit,
    PerSession,
    Shared,
}

impl KeepCookies {
    pub(super) const ALL: [Self; 3] = [Self::UntilQuit, Self::PerSession, Self::Shared];

    /// Persisted in preferences.
    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::UntilQuit => "until-quit",
            Self::PerSession => "per-session",
            Self::Shared => "shared",
        }
    }

    /// An unknown id falls back to the choice that keeps the least.
    pub(super) fn from_saved(id: Option<&str>) -> Self {
        Self::ALL.into_iter().find(|choice| Some(choice.id()) == id).unwrap_or_default()
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::UntilQuit => rust_i18n::t!("app.web_pane.cookies_until_quit"),
            Self::PerSession => rust_i18n::t!("app.web_pane.cookies_per_session"),
            Self::Shared => rust_i18n::t!("app.web_pane.cookies_shared"),
        }
        .to_string()
    }

    /// The store for `session`. A thread that has no id yet keeps nothing.
    pub(super) fn scope(self, session: Option<&str>) -> CookieScope {
        match (self, session) {
            (Self::Shared, _) => CookieScope::Named("shared".to_owned()),
            (Self::PerSession, Some(session)) => CookieScope::Named(session_store(session)),
            (Self::UntilQuit | Self::PerSession, _) => CookieScope::Memory,
        }
    }
}

/// Which data store a page uses. A page keeps its store for life.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CookieScope {
    Memory,
    Named(String),
}

/// Name of the store that belongs to one session.
pub(super) fn session_store(session: &str) -> String {
    format!("session:{session}")
}

/// Width the page is laid out for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PageWidth {
    #[default]
    Fit,
    Tablet,
    Phone,
}

impl PageWidth {
    pub(super) const ALL: [Self; 3] = [Self::Fit, Self::Tablet, Self::Phone];

    pub(super) const fn pixels(self) -> Option<f32> {
        match self {
            Self::Fit => None,
            Self::Tablet => Some(768.),
            Self::Phone => Some(390.),
        }
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::Fit => rust_i18n::t!("app.web_pane.width_fit"),
            Self::Tablet => rust_i18n::t!("app.web_pane.width_tablet"),
            Self::Phone => rust_i18n::t!("app.web_pane.width_phone"),
        }
        .to_string()
    }
}

/// Why the last thing did not work. The next successful load clears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WebNotice {
    /// A guard is missing, so no page may be shown.
    Setup,
    Address(PageUrlError),
    Refused(Refusal),
    /// Only a frame inside the page was stopped.
    FrameRefused(Refusal),
    Failed(LoadFailure),
    Crashed,
    ScreenshotFailed,
}

impl WebNotice {
    /// Whether doing the same thing again can help.
    pub(super) const fn can_retry(self) -> bool {
        matches!(self, Self::Setup | Self::Failed(_) | Self::Crashed)
    }

    pub(super) fn message(self) -> String {
        match self {
            Self::Setup => rust_i18n::t!("app.web_pane.setup_failed"),
            Self::Address(error)
            | Self::Refused(Refusal::Address(error))
            | Self::FrameRefused(Refusal::Address(error)) => match error {
                PageUrlError::Invalid => rust_i18n::t!("app.web_pane.address_invalid"),
                PageUrlError::Scheme => rust_i18n::t!("app.web_pane.address_scheme"),
                PageUrlError::Credentials => rust_i18n::t!("app.web_pane.address_credentials"),
                PageUrlError::NonPublicHost => rust_i18n::t!("app.web_pane.address_private"),
            },
            Self::Refused(Refusal::LocalFromPublic) | Self::FrameRefused(Refusal::LocalFromPublic) => {
                rust_i18n::t!("app.web_pane.refused_local")
            }
            Self::Refused(Refusal::Download) | Self::FrameRefused(Refusal::Download) => {
                rust_i18n::t!("app.web_pane.refused_download")
            }
            Self::Refused(Refusal::Upload) | Self::FrameRefused(Refusal::Upload) => {
                rust_i18n::t!("app.web_pane.refused_upload")
            }
            Self::Failed(LoadFailure::Offline) => rust_i18n::t!("app.web_pane.failed_offline"),
            Self::Failed(LoadFailure::NotFound | LoadFailure::Unreachable) => {
                rust_i18n::t!("app.web_pane.failed_unreachable")
            }
            Self::Failed(LoadFailure::TimedOut) => rust_i18n::t!("app.web_pane.failed_timeout"),
            Self::Failed(LoadFailure::Certificate) => rust_i18n::t!("app.web_pane.failed_certificate"),
            Self::Failed(LoadFailure::Other) => rust_i18n::t!("app.web_pane.failed_other"),
            Self::Crashed => rust_i18n::t!("app.web_pane.crashed"),
            Self::ScreenshotFailed => rust_i18n::t!("app.web_pane.screenshot_failed"),
        }
        .to_string()
    }
}

/// A page on screen. Fields drop in order: GPUI lets go of the view first.
pub(super) struct LivePage {
    pub(super) native: NativeView,
    pub(super) page: BrowserPage,
    pub(super) _events: Task<()>,
}

pub(super) struct WebPaneState {
    pub(super) live: Option<LivePage>,
    /// Where the page, or the one being built, keeps its cookies.
    pub(super) scope: Option<CookieScope>,
    /// Builds the page. The address to load is `requested`.
    pub(super) starting: Option<Task<()>>,
    /// The last address the user asked for, until it is shown.
    pub(super) requested: Option<PageUrl>,
    pub(super) status: PageStatus,
    pub(super) notice: Option<WebNotice>,
    pub(super) address: Entity<InputState>,
    pub(super) width: PageWidth,
    /// Cookies that last until the app quits, also while the tab is closed.
    pub(super) memory: Option<CookieStore>,
    /// The agent's hold on the page.
    pub(super) control: Option<WebControl>,
    /// The turn in which the user took the page back, until its agent has
    /// heard of it.
    pub(super) taken_back_in: Option<String>,
    /// Show the page in the small window while the side pane does not have it.
    pub(super) small: bool,
    /// The turn in which the user made the page small. Its agent may not undo
    /// that.
    pub(super) kept_small_in: Option<String>,
    pub(super) corner: FloatCorner,
    pub(super) float_bounds: FloatBounds,
    _address_events: Subscription,
}

impl WebPaneState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DesktopView>) -> Self {
        let address = cx.new(|cx| {
            InputState::new(window, cx).placeholder(rust_i18n::t!("app.web_pane.address_placeholder").to_string())
        });
        let events = cx.subscribe_in(&address, window, |view, _, event, window, cx| match event {
            InputEvent::PressEnter { .. } => view.open_typed_address(window, cx),
            // Leaving the field shows where the page really is again.
            InputEvent::Blur => view.show_web_address(window, cx),
            _ => {}
        });
        Self {
            live: None,
            scope: None,
            starting: None,
            requested: None,
            status: PageStatus::default(),
            notice: None,
            address,
            width: PageWidth::default(),
            memory: None,
            control: None,
            taken_back_in: None,
            small: false,
            kept_small_in: None,
            corner: FloatCorner::default(),
            float_bounds: FloatBounds::default(),
            _address_events: events,
        }
    }

    /// Stop the page and forget where it was. Cookies stay in their store. An
    /// agent that had the page loses it.
    pub(super) fn close(&mut self) {
        self.control = None;
        self.small = false;
        self.live = None;
        self.scope = None;
        self.starting = None;
        self.requested = None;
        self.status = PageStatus::default();
        self.notice = None;
    }

    /// Whether a page is on its way, including the first one.
    pub(super) fn loading(&self) -> bool {
        self.starting.is_some() || self.status.loading
    }

    /// Focus of the live page, for as long as there is one to see.
    pub(super) fn page_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.live
            .as_ref()
            .filter(|_| self.status.url.is_some())
            .map(|live| live.native.focus_handle(cx))
    }
}
