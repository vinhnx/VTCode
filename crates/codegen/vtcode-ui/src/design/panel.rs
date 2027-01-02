//! Border sets for panel chrome, by terminal capability.

use ratatui::symbols::border;
use vtcode_commons::terminal_capabilities::BoxGlyphTier;

/// Chrome for terminals that cannot render Unicode box drawing.
///
/// Ratatui's `BorderType::Plain` still draws `┌─┐│└┘`, so the ASCII rung of the
/// capability ladder needs its own set: the point of detecting a non-Unicode
/// terminal is to avoid mojibake, not to pick a different Unicode style.
pub(crate) const ASCII_BORDER_SET: border::Set<'static> = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

/// Panel chrome for a capability tier.
pub(crate) fn border_set_for_tier(tier: BoxGlyphTier) -> border::Set<'static> {
    match tier {
        BoxGlyphTier::RichUnicode => ratatui::widgets::BorderType::HeavyDoubleDashed.to_border_set(),
        BoxGlyphTier::Unicode => ratatui::widgets::BorderType::Rounded.to_border_set(),
        BoxGlyphTier::Ascii => ASCII_BORDER_SET,
    }
}

/// The canonical panel chrome for this terminal.
///
/// Reads the capability verdict once per process, so a bordered panel costs no
/// per-frame environment probing.
pub(crate) fn canonical_border_set() -> border::Set<'static> {
    border_set_for_tier(vtcode_commons::terminal_capabilities::box_glyph_tier())
}

/// Degrade a preferred set to ASCII when the terminal cannot render Unicode.
///
/// Chrome that keeps a fixed Unicode style calls this instead of hard-coding a
/// border set, so no surface draws mojibake on a non-Unicode terminal.
pub(crate) fn border_set_with_fallback(preferred: border::Set<'static>) -> border::Set<'static> {
    match vtcode_commons::terminal_capabilities::box_glyph_tier() {
        BoxGlyphTier::Ascii => ASCII_BORDER_SET,
        _ => preferred,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambiguous_wide_terminal_degrades_to_ascii_chrome() {
        // Every Unicode box-drawing glyph is UAX #11 ambiguous, so a terminal
        // that renders the set double-width breaks all of them; ASCII is the
        // only safe chrome (nextest isolates the one-time verdict override).
        vtcode_commons::terminal_capabilities::set_ambiguous_width(
            vtcode_commons::ui_protocol::AmbiguousWidthMode::Wide,
        );
        assert_eq!(vtcode_commons::terminal_capabilities::box_glyph_tier(), BoxGlyphTier::Ascii);
        let preferred = ratatui::widgets::BorderType::Rounded.to_border_set();
        assert_eq!(border_set_with_fallback(preferred), ASCII_BORDER_SET);
        assert_eq!(canonical_border_set(), ASCII_BORDER_SET);
    }
}
