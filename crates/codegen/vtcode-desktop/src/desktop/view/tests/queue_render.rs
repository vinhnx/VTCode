//! Geometry contracts for the queued-prompt panel.

use super::*;

#[gpui_kit::test]
fn queued_header_matches_entry_card_content_inset(cx: &mut TestAppContext) {
    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            view.prompt_queue.queue_depth = 1;
            view.prompt_queue.queue_previews = vec!["queued".to_string()];
        });
        window.render_frame(cx);

        let title = window.find("queued-messages-title").bounds();
        let card = window.find(gpui_kit::ElementId::named_usize("queued-row", 0)).bounds();
        assert_eq!(
            title.origin.x - card.origin.x,
            super::super::themes::layout::padding::ROW_INSET.to_pixels(window.rem_size()),
            "header and entry text share the row inset: {title:?} vs {card:?}"
        );
    })
    .unwrap();
}
