//! Token totals in the notation the CLI uses.

pub(super) fn format_token_total(tokens: u64) -> String {
    vtcode_commons::tokens::format_token_count(usize::try_from(tokens).unwrap_or(usize::MAX))
}
