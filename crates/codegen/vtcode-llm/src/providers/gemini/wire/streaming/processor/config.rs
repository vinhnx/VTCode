//! Configuration and progress-callback type for the Gemini streaming processor.

use std::time::Duration;

/// Configuration for the streaming processor
#[derive(Debug, Clone)]
pub struct StreamingConfig {
    /// Timeout for reading each chunk
    pub(super) chunk_timeout: Duration,
    /// Maximum time to wait for the first chunk
    pub(super) first_chunk_timeout: Duration,
    /// Maximum total time for entire streaming request (0 means no limit)
    pub(super) total_timeout: Duration,
    /// Buffer size for chunk processing
    pub(super) buffer_size: usize,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            chunk_timeout: Duration::from_secs(30),
            first_chunk_timeout: Duration::from_secs(60),
            total_timeout: Duration::from_secs(600),
            buffer_size: 1024,
        }
    }
}

impl StreamingConfig {
    /// Create config with custom total timeout (in seconds)
    pub(crate) fn with_total_timeout(total_timeout_secs: u64) -> Self {
        Self {
            total_timeout: Duration::from_secs(total_timeout_secs),
            ..Default::default()
        }
    }
}

/// Callback for streaming timeout progress updates
pub type ProgressCallback = Box<dyn Fn(f32) + Send + Sync>;
