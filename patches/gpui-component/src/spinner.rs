use crate::{Icon, IconName, Sizable, Size};
use gpui::{
    Animation, AnimationExt as _, App, Easing, Hsla, IntoElement, ParentElement, RenderOnce, Styled as _,
    TimedTransformation, Transformation, Window, div, percentage, prelude::FluentBuilder as _,
};
use std::time::Duration;

/// A cycling loading spinner.
#[derive(IntoElement)]
pub struct Spinner {
    size: Size,
    icon: Icon,
    speed: Duration,
    easing: SpinnerEasing,
    color: Option<Hsla>,
}

/// Default spinners animate in the retained scene. Custom easing keeps the
/// element-animation path because arbitrary closures cannot be represented by
/// GPUI's [`Easing`] enum.
enum SpinnerEasing {
    Timed(TimedTransformation),
    Custom(Box<dyn Fn(f32) -> f32>),
}

impl Spinner {
    /// Create a new loading spinner.
    pub fn new() -> Self {
        let speed = Duration::from_secs_f64(0.8);
        Self {
            size: Size::Medium,
            speed,
            easing: SpinnerEasing::Timed(
                TimedTransformation::rotation(speed, Transformation::default())
                    .with_easing(Easing::EaseInOut)
                    .with_max_fps(30.),
            ),
            icon: Icon::new(IconName::Loader),
            color: None,
        }
    }

    /// Set specified icon for the spinner.
    ///
    /// Default is [`IconName::Loader`].
    ///
    /// Please ensure the icon used is suitable for a loading spinner.
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = icon.into();
        self
    }

    /// Set the icon color.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// Set the easing function.
    pub fn ease(mut self, easing: impl Fn(f32) -> f32 + 'static) -> Self {
        self.easing = SpinnerEasing::Custom(Box::new(easing));
        self
    }
}

impl Sizable for Spinner {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon = self
            .icon
            .with_size(self.size)
            .when_some(self.color, |this, color| this.text_color(color));
        let child = match self.easing {
            SpinnerEasing::Timed(transformation) => {
                let text_size = window.text_style().font_size.to_pixels(window.rem_size());
                icon.resolved(cx)
                    .into_svg(text_size, window.text_style().color)
                    .with_timed_transformation(transformation)
                    .into_any_element()
            }
            SpinnerEasing::Custom(easing) => icon
                .with_animation(
                    "circle",
                    Animation::new(self.speed).repeat().with_easing(easing),
                    |this, delta| {
                        // Easing may overshoot `0..=1`; `percentage`
                        // accepts a fraction of one turn only.
                        this.transform(Transformation::rotate(percentage(delta.clamp(0., 1.))))
                    },
                )
                .into_any_element(),
        };
        div().child(child).into_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc, time::Duration};

    use super::*;
    use gpui::{Context, Render, SpriteAnimationId, TestAppContext, px, size};

    const SPINNER_SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="none" stroke="currentColor"/></svg>"#;

    fn inline_spinner() -> Spinner {
        Spinner::new().icon(Icon::default().data(SPINNER_SVG))
    }

    #[gpui::test]
    fn timed_spinner_animates_without_rerendering_its_host(cx: &mut TestAppContext) {
        let renders = Rc::new(Cell::new(0usize));
        struct TimedSpinnerHost(Rc<Cell<usize>>);

        impl Render for TimedSpinnerHost {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.0.set(self.0.get() + 1);
                inline_spinner()
            }
        }

        let window = cx.open_window(size(px(80.), px(80.)), |_, _| TimedSpinnerHost(renders.clone()));
        cx.run_until_parked();
        assert_eq!(renders.get(), 1);

        let before = window
            .update(cx, |_, window, _| {
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .filter(|sprite| sprite.animation != SpriteAnimationId::NONE)
                    .count()
            })
            .unwrap();
        assert_eq!(before, 1, "the inline SVG must create an animated scene sprite");
        assert_eq!(renders.get(), 1, "scene-time rotation must not rerender the host");

        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        let after = window
            .update(cx, |_, window, _| {
                window
                    .rendered_scene()
                    .monochrome_sprites
                    .iter()
                    .filter(|sprite| sprite.animation != SpriteAnimationId::NONE)
                    .count()
            })
            .unwrap();
        assert_eq!(after, 1, "the retained scene must keep the animation without a host render");
        assert_eq!(renders.get(), 1, "elapsed time alone must not invalidate the host");
    }

    #[test]
    fn default_spinner_uses_scene_animation_and_custom_easing_stays_supported() {
        assert!(
            matches!(Spinner::new().easing, SpinnerEasing::Timed(_)),
            "the common path must not allocate a boxed easing closure"
        );
        assert!(
            matches!(Spinner::new().ease(|delta| delta).easing, SpinnerEasing::Custom(_)),
            "custom easing must retain the element-animation fallback"
        );
    }

    struct SpinnerHost;

    impl Render for SpinnerHost {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            inline_spinner()
        }
    }

    #[gpui::test]
    fn reduced_motion_spinner_is_static_and_requests_no_frame(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.open_window(size(px(100.), px(100.)), |_, _| SpinnerHost);
        cx.run_until_parked();

        assert_eq!(
            window
                .update(cx, |_, window, _| {
                    window
                        .rendered_scene()
                        .monochrome_sprites
                        .iter()
                        .filter(|sprite| sprite.animation != SpriteAnimationId::NONE)
                        .count()
                })
                .unwrap(),
            0,
            "reduced motion must paint the inline SVG without a scene animation"
        );

        assert_eq!(
            window
                .update(cx, |_, window, cx| window.simulate_next_frame(cx))
                .unwrap(),
            0
        );
    }

    /// A back easing leaves `0..=1` near its end. A rotation is periodic, but
    /// `percentage` only accepts a fraction of one turn, so an overshooting
    /// easing must stay inside that range instead of tripping its assertion.
    #[gpui::test]
    fn an_overshooting_easing_stays_within_one_turn(cx: &mut TestAppContext) {
        use gpui::Context;

        fn ease_out_back(t: f32) -> f32 {
            const C1: f32 = 1.70158;
            const C3: f32 = C1 + 1.;
            1. + C3 * (t - 1.).powi(3) + C1 * (t - 1.).powi(2)
        }

        struct OvershootHost;

        impl Render for OvershootHost {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                inline_spinner().ease(ease_out_back)
            }
        }

        let (_, cx) = cx.add_window_view(|_, _| OvershootHost);
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
        // Halfway through the 0.8 s cycle the back curve is past 1.
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.update(|window, cx| {
            window.draw(cx).clear(cx);
        });
    }
}
