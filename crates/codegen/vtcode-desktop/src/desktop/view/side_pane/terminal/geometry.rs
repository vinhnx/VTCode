//! Pure geometry between the painted grid, terminal cells, and pointer positions.

use gpui_kit::Pixels;

/// Monospace column width from the text system (`M` advance). Falls back
/// to the 0.6 ratio (the headless platform's exact advance) when the font
/// cannot resolve, so mapping stays total instead of failing closed.
pub(super) fn terminal_column_width(
    text_system: &gpui_kit::TextSystem,
    mono_family: &gpui_kit::SharedString,
    mono_size: Pixels,
) -> f32 {
    let font_id = text_system.resolve_font(&gpui_kit::font(mono_family.clone()));
    text_system
        .advance(font_id, mono_size, 'M')
        .ok()
        .map(|advance| f32::from(advance.width))
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or(mono_size.as_f32() * 0.6)
}

/// Left edge and width of a run that starts at `column`, on whole pixels.
/// Layout rounds each box, so laying runs end to end would add up those
/// roundings; edges computed from the column stay on the grid and touch.
pub(super) fn terminal_run_span(column: usize, columns: usize, char_width: f32) -> (f32, f32) {
    let edge = |column: usize| (column as f32 * char_width).round();
    let left = edge(column);
    (left, edge(column + columns) - left)
}

/// Window-space pointer position to visible grid cell. `None` before the
/// grid or past its end (fail-closed); short lines clamp to the last column
/// so clicks past the text still select.
///
/// Both arguments are in window coordinates: the probe records prepaint
/// bounds and pointer events report the same space. `relative_to` converts
/// once into grid-local coordinates — the origin must not be applied again.
pub(super) fn terminal_cell_for_point(
    pointer_in_window: gpui_kit::Point<Pixels>,
    grid_origin_in_window: gpui_kit::Point<Pixels>,
    row_height: f32,
    char_width: f32,
    rows: usize,
    columns: usize,
) -> Option<(usize, usize)> {
    if rows == 0 || columns == 0 || row_height <= 0.0 || char_width <= 0.0 {
        return None;
    }
    let pointer_in_grid = pointer_in_window.relative_to(&grid_origin_in_window);
    let dx = f32::from(pointer_in_grid.x);
    let dy = f32::from(pointer_in_grid.y);
    if dx < 0.0 || dy < 0.0 {
        return None;
    }
    let row = (dy / row_height).floor();
    if row >= rows as f32 {
        return None;
    }
    let column = (dx / char_width).floor().clamp(0.0, (columns - 1) as f32);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "both operands are finite and within small grid bounds"
    )]
    let cell = (row as usize, column as usize);
    Some(cell)
}

/// GPUI default text line height as a multiple of font size
/// (`gpui_pre::geometry::phi`, pinned crate). The laid-out test trips on drift.
#[allow(clippy::approx_constant, reason = "must match the framework literal bitwise")]
const TERMINAL_LINE_HEIGHT_FACTOR: f32 = 1.618_034;

/// Terminal row height: GPUI's default line height for the mono size,
/// mirroring style resolution exactly (factor times size, rounded).
pub(super) fn terminal_row_height(mono_size: Pixels) -> f32 {
    (mono_size.as_f32() * TERMINAL_LINE_HEIGHT_FACTOR).round()
}

/// Grid rows for a height: floor toward fit (a partial row would clip),
/// at least one, capped for sanity. `None` when uncomputable (caller keeps
/// current rows).
pub(super) fn terminal_rows_for_height(height_px: f32, row_height_px: f32) -> Option<u16> {
    if !height_px.is_finite() || height_px <= 0.0 || !row_height_px.is_finite() || row_height_px <= 0.0 {
        return None;
    }
    let rows = (height_px / row_height_px).floor().clamp(1.0, 512.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped integral 1..=512; conversion is exact and positive"
    )]
    Some(rows as u16)
}

/// Grid columns for a content width: floor toward fit (a partial column
/// would clip), at least one, capped for sanity. `None` when uncomputable
/// (caller keeps current columns).
pub(super) fn terminal_cols_for_width(width_px: f32, char_width_px: f32) -> Option<u16> {
    if !width_px.is_finite() || width_px <= 0.0 || !char_width_px.is_finite() || char_width_px <= 0.0 {
        return None;
    }
    let columns = (width_px / char_width_px).floor().clamp(1.0, 512.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped integral 1..=512; conversion is exact and positive"
    )]
    Some(columns as u16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn terminal_rows_for_height_floors_and_guards() {
        assert_eq!(terminal_rows_for_height(240.0, 18.0), Some(13));
        assert_eq!(terminal_rows_for_height(36.0, 18.0), Some(2));
        assert_eq!(terminal_rows_for_height(10.0, 18.0), Some(1));
        assert_eq!(terminal_rows_for_height(10000.0, 18.0), Some(512));
        assert_eq!(terminal_rows_for_height(-5.0, 18.0), None);
        assert_eq!(terminal_rows_for_height(240.0, 0.0), None);
        assert_eq!(terminal_rows_for_height(f32::NAN, 18.0), None);
        assert_eq!(terminal_rows_for_height(240.0, f32::NAN), None);
    }

    #[test]
    fn runs_touch_and_never_drift_off_their_columns() {
        let width = 8.43;
        let mut right = 0.0;
        for column in (0..200).step_by(2) {
            let (left, span) = terminal_run_span(column, 2, width);
            assert_eq!(left, right, "no gap or overlap at column {column}");
            assert!((left - column as f32 * width).abs() <= 0.5, "column {column} drifted");
            right = left + span;
        }
        assert_eq!(right, 1686.0);
    }

    #[test]
    fn terminal_row_height_scales_mono_size() {
        assert_eq!(terminal_row_height(px(13.)), 21.0);
        assert_eq!(terminal_row_height(px(16.)), 26.0);
    }

    #[test]
    fn terminal_cell_for_point_maps_offsets_and_clamps() {
        use gpui_kit::{point, px};
        let origin = point(px(10.), px(20.));
        // Exact cell corners floor into their cell; centers land inside.
        assert_eq!(terminal_cell_for_point(point(px(10.), px(20.)), origin, 21.0, 8.0, 4, 40), Some((0, 0)));
        assert_eq!(terminal_cell_for_point(point(px(34.), px(62.)), origin, 21.0, 8.0, 4, 40), Some((2, 3)));
        // Past the text but inside the grid: clamp to the last column.
        assert_eq!(
            terminal_cell_for_point(point(px(10. + 80. * 8.), px(20.)), origin, 21.0, 8.0, 4, 80),
            Some((0, 79))
        );
        // Before the grid or past its rows: fail closed.
        assert_eq!(terminal_cell_for_point(point(px(9.), px(20.)), origin, 21.0, 8.0, 4, 40), None);
        assert_eq!(terminal_cell_for_point(point(px(10.), px(19.)), origin, 21.0, 8.0, 4, 40), None);
        assert_eq!(terminal_cell_for_point(point(px(10.), px(20. + 4. * 21.)), origin, 21.0, 8.0, 4, 40), None);
        // Degenerate metrics or grids never map.
        assert_eq!(terminal_cell_for_point(origin, origin, 0.0, 8.0, 4, 40), None);
        assert_eq!(terminal_cell_for_point(origin, origin, 21.0, 0.0, 4, 40), None);
        assert_eq!(terminal_cell_for_point(origin, origin, 21.0, 8.0, 0, 40), None);
    }

    #[test]
    fn terminal_cols_for_width_floors_and_clamps() {
        assert_eq!(terminal_cols_for_width(800.0, 8.0), Some(100));
        assert_eq!(terminal_cols_for_width(803.0, 8.0), Some(100));
        assert_eq!(terminal_cols_for_width(7.0, 8.0), Some(1));
        assert_eq!(terminal_cols_for_width(100_000.0, 8.0), Some(512));
        assert_eq!(terminal_cols_for_width(0.0, 8.0), None);
        assert_eq!(terminal_cols_for_width(800.0, 0.0), None);
        assert_eq!(terminal_cols_for_width(f32::NAN, 8.0), None);
        assert_eq!(terminal_cols_for_width(800.0, f32::INFINITY), None);
    }
}
