//! Appearance controls: the reasoning-effort and contrast sliders, their
//! subscriptions and drag state, and the focus stops for the effort,
//! contrast, and reduced-motion controls.
//! Extracted from `DesktopView` as an embedded sub-state cluster.

use super::*;

/// Retained per-view state owned by `DesktopView` as `appearance_controls`; field
/// doc comments carry the invariants.
pub(crate) struct AppearanceControlsState {
    pub(super) effort_slider: Option<Entity<gpui_kit::component::slider::SliderState>>,
    /// Last observed effort-slider value. Kit emits a notify on every drag tick,
    /// even when the snapped value is unchanged; the observer only repaints the
    /// palette when this differs, so an equal write costs no full-view render.
    pub(super) observed_effort_slider_value: Option<gpui_kit::component::slider::SliderValue>,
    pub(super) contrast_slider: Entity<gpui_kit::component::slider::SliderState>,
    pub(super) contrast_focus: FocusHandle,
    /// Tab stop for the reduced-motion segmented choice (Kit tabs do not own
    /// focus); arrow/Home/End move the selection through the wrapper.
    pub(super) motion_choice_focus: FocusHandle,
    pub(super) _contrast_slider_subscription: Subscription,
    /// Persists contrast on `Release` and on discrete (non-drag) `Change`s such
    /// as assistive-technology increments; never per pointer-drag tick.
    pub(super) _contrast_event_subscription: Subscription,
    /// True while the pointer is held on the contrast slider, so a drag writes
    /// once on `Release` instead of an fsync per `Change` tick.
    pub(super) contrast_drag_active: bool,
    pub(super) effort_focus: FocusHandle,
    pub(super) _effort_slider_subscriptions: Vec<Subscription>,
}

impl AppearanceControlsState {
    pub(super) fn new(
        cx: &mut Context<DesktopView>,
        contrast_slider: Entity<gpui_kit::component::slider::SliderState>,
        contrast_slider_subscription: Subscription,
        contrast_event_subscription: Subscription,
    ) -> Self {
        Self {
            effort_slider: None,
            observed_effort_slider_value: None,
            contrast_slider,
            contrast_focus: cx.focus_handle().tab_stop(true),
            motion_choice_focus: cx.focus_handle().tab_stop(true),
            _contrast_slider_subscription: contrast_slider_subscription,
            _contrast_event_subscription: contrast_event_subscription,
            contrast_drag_active: false,
            effort_focus: cx.focus_handle().tab_stop(true),
            _effort_slider_subscriptions: Vec::new(),
        }
    }
}
