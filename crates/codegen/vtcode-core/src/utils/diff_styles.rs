// Diff color palette for consistent git diff styling
// Centralizes RGB color values for additions/deletions
//!
//! Re-exports from vtcode-commons for backward compatibility.

pub use vtcode_commons::styling::{
    DiffColorLevel, DiffTheme, diff_add_bg, diff_add_word_bg, diff_del_bg, diff_del_word_bg,
};
