//! Geometry contracts of the changed-files card.

use super::*;

/// The relationships are rem-based, so they must survive font zoom.
#[gpui_kit::test]
fn card_header_and_rows_share_one_spine_and_type_scale_at_every_zoom(cx: &mut TestAppContext) {
    use crate::desktop::transcript::{DiffFile, DiffFileKind, TurnFile};

    const PATHS: [&str; 4] = ["src/a/mod.rs", "src/b/mod.rs", "src/edited.rs", "src/more.rs"];

    let (window, view) = open_desktop(cx);
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, _| {
            let mut answer = TranscriptItem::new("align".into(), "assistant".into(), "VT Code".into(), "Done.".into());
            answer.turn_files = PATHS
                .iter()
                .map(|path| TurnFile {
                    file: DiffFile { path: (*path).to_owned(), kind: DiffFileKind::Add },
                    counts: Some((5, 2)),
                })
                .collect();
            answer.turn_file_totals = Some((20, 8));
            answer.turn_files_incomplete = true;
            view.transcript.push(answer);
        });
        for font_size in [16, 24] {
            view.update(cx, |view, cx| {
                view.preferences.ui_font_size = Some(font_size);
                view.apply_typography(cx);
            });
            window.render_frame(cx);
            window.render_frame(cx);

            let title = window.find("turn-files-title-align").bounds();
            let status = window.find("turn-files-status-align").bounds();
            let icon = window.find("turn-file-icon-align-src/edited.rs").bounds();
            assert!(
                (title.origin.x - icon.origin.x).abs() <= px(1.),
                "header and rows share CHANGE_CARD_SPINE at {font_size}: {title:?} vs {icon:?}"
            );
            assert!(
                (status.size.height - title.size.height).abs() <= px(1.),
                "status and title share ROW type at {font_size}: {status:?} vs {title:?}"
            );
            let names: Vec<_> = PATHS[..3]
                .iter()
                .map(|path| window.find(format!("turn-file-path-align-{path}")).bounds().origin.x)
                .collect();
            assert!(names.iter().all(|x| *x == names[0]), "names share one edge at {font_size}: {names:?}");
            let more = window.find("turn-files-toggle-label-align").bounds();
            assert!(
                (more.origin.x - names[0]).abs() <= px(1.),
                "the page toggle continues the name column at {font_size}: {more:?} vs {names:?}"
            );
        }

        // Only files that share a name need their directory.
        assert!(window.try_find("turn-file-directory-align-src/a/mod.rs").is_some());
        assert!(window.try_find("turn-file-directory-align-src/b/mod.rs").is_some());
        assert!(window.try_find("turn-file-directory-align-src/edited.rs").is_none());
    })
    .unwrap();
}
