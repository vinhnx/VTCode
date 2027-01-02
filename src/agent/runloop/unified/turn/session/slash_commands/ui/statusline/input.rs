use anyhow::{Context, Result};

pub(super) fn parse_statusline_millis(value: &str, label: &str) -> Result<u64> {
    value
        .trim()
        .parse::<u64>()
        .with_context(|| format!("Failed to parse {label} as milliseconds"))
}
