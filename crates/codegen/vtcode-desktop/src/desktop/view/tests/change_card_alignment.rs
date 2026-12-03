//! Geometry contracts shared by the two change-summary cards.

use super::*;

#[gpui_kit::test]
fn turn_files_header_and_rows_share_the_change_card_spine_and_type_scale(cx: &mut TestAppContext) {
    use crate::desktop::transcript::{DiffFile, DiffFileKind, TurnFile};

    const PATH: &str = "src/edited.rs";

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut answer =
                TranscriptItem::new("turn-align".into(), "assistant".into(), "VT Code".into(), "Done.".into());
            answer.turn_files = vec![TurnFile {
                file: DiffFile { path: PATH.into(), kind: DiffFileKind::Update },
                counts: Some((5, 2)),
            }];
            answer.turn_file_totals = Some((5, 2));
            answer.turn_files_incomplete = true;
            view.transcript.push(answer);
        });
        window.render_frame(cx);

        let title = window.find("turn-files-title-turn-align").bounds();
        let status = window.find("turn-files-status-turn-align").bounds();
        let path = window.find(format!("turn-file-path-turn-align-{PATH}")).bounds();
        assert!(
            (title.origin.x - path.origin.x).abs() <= px(1.),
            "header and file path share CHANGE_CARD_SPINE: {title:?} vs {path:?}"
        );
        assert!(
            (status.size.height - title.size.height).abs() <= px(1.),
            "partial status and title share ROW type: {status:?} vs {title:?}"
        );
    })
    .unwrap();
}
