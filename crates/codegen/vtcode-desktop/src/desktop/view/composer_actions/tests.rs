use super::*;
use gpui_kit::component::slider::SliderValue;

#[test]
fn effort_slider_guard_skips_repeated_snapped_values() {
    let mut observed = None;
    assert!(effort_slider_value_changed(&mut observed, SliderValue::Single(1.)));
    assert!(!effort_slider_value_changed(&mut observed, SliderValue::Single(1.)));
    assert!(effort_slider_value_changed(&mut observed, SliderValue::Single(2.)));
    assert!(!effort_slider_value_changed(&mut observed, SliderValue::Single(2.)));
    assert_eq!(observed, Some(SliderValue::Single(2.)));
    // A range is a distinct value even when its start matches the single.
    assert!(effort_slider_value_changed(&mut observed, SliderValue::Range(2., 3.)));
}

