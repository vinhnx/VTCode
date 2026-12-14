/// Configuration for HTTP client optimization
#[derive(Clone)]
pub struct ClientConfig {
    /// Maximum number of idle connections per host
    pub pool_max_idle_per_host: usize,
    /// User agent string
    pub user_agent: String,
}

const USER_AGENT_DEFAULT: &str = "vtcode/1.0.0";
const USER_AGENT_HIGH_THROUGHPUT: &str = "vtcode/1.0.0-high-throughput";
const USER_AGENT_LOW_MEMORY: &str = "vtcode/1.0.0-low-memory";

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            pool_max_idle_per_host: 10,
            user_agent: USER_AGENT_DEFAULT.into(),
        }
    }
}

impl ClientConfig {
    /// Configuration optimized for high-throughput scenarios
    pub fn high_throughput() -> Self {
        Self {
            pool_max_idle_per_host: 20,
            user_agent: USER_AGENT_HIGH_THROUGHPUT.into(),
        }
    }

    /// Configuration optimized for low memory usage (< 100MB target)
    pub fn low_memory() -> Self {
        Self {
            pool_max_idle_per_host: 3,
            user_agent: USER_AGENT_LOW_MEMORY.into(),
        }
    }
}
