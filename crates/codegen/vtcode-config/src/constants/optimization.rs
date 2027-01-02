/// File read cache defaults
pub(crate) const FILE_READ_CACHE_MIN_SIZE_BYTES: usize = 256 * 1024; // 256 KB
pub(crate) const FILE_READ_CACHE_MAX_SIZE_BYTES: usize = 10 * 1024 * 1024; // 10 MB
pub(crate) const FILE_READ_CACHE_TTL_SECS: u64 = 300;

/// Absolute ceiling on the number of lines a single `read_file` call may
/// return (line-based reads). Larger requests are clamped and the response
/// carries a `next_read_args` continuation so the agent can page forward.
pub const DEFAULT_MAX_READ_LINES: usize = 400;
