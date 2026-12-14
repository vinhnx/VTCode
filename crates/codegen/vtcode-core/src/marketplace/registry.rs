//! Marketplace registry for managing known marketplaces

use hashbrown::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use super::MarketplaceId;

/// Source of a marketplace
#[derive(Debug, Clone, Deserialize, Serialize)]
pub enum MarketplaceSource {
    /// GitHub repository (owner/repo format)
    GitHub {
        /// Unique identifier for this source.
        id: String,
        /// Repository owner.
        owner: String,
        /// Repository name.
        repo: String,
        /// Optional branch, tag, or commit refspec.
        refspec: Option<String>,
    },
    /// Git URL with optional refspec
    Git {
        /// Unique identifier for this source.
        id: String,
        /// Git clone URL.
        url: String,
        /// Optional branch, tag, or commit refspec.
        refspec: Option<String>,
    },
    /// Local directory path
    Local {
        /// Unique identifier for this source.
        id: String,
        /// Filesystem path to the marketplace directory.
        path: String,
    },
    /// Remote URL to a marketplace manifest
    Remote {
        /// Unique identifier for this source.
        id: String,
        /// HTTP/HTTPS URL to the manifest file.
        url: String,
    },
}

impl MarketplaceSource {
    /// Return the identifier for this marketplace source.
    pub fn id(&self) -> &str {
        match self {
            MarketplaceSource::GitHub { id, .. } => id,
            MarketplaceSource::Git { id, .. } => id,
            MarketplaceSource::Local { id, .. } => id,
            MarketplaceSource::Remote { id, .. } => id,
        }
    }
}

/// Registry for managing marketplaces
pub struct MarketplaceRegistry {
    /// Base directory for marketplace data
    #[expect(
        dead_code,
        reason = "Intentional compatibility, platform, test, or API-shape suppression."
    )]
    base_dir: PathBuf,

    /// Registered marketplaces
    marketplaces: RwLock<HashMap<MarketplaceId, MarketplaceSource>>,
}

impl MarketplaceRegistry {
    /// Create a new registry rooted at the given base directory.
    pub fn new(base_dir: PathBuf) -> Self {
        Self {
            base_dir,
            marketplaces: RwLock::new(HashMap::new()),
        }
    }

    /// Add a new marketplace source
    pub async fn add_marketplace(&self, source: MarketplaceSource) -> Result<()> {
        let mut marketplaces = self.marketplaces.write().await;
        marketplaces.insert(MarketplaceId::from(source.id()), source);
        Ok(())
    }
}
