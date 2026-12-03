//! Compile-time and style-level guards for shared desktop design-system rules.

use super::*;
use crate::desktop::view::components::DesktopTagExt;
use gpui_kit::component::tag::Tag;

#[test]
fn compact_tags_use_the_12px_type_floor() {
    let mut tag = Tag::secondary().small_floor();
    assert_eq!(tag.text_style().font_size, Some(gpui_kit::rems(0.75).into()));
}
