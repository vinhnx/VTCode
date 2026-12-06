use crate::tui::core_tui::app::types::TrustMode;
use hashbrown::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct TrustSetting {
    mode: TrustMode,
}

pub struct TrustManager {
    settings: HashMap<String, TrustSetting>,
    session_cache: HashSet<String>,
}

impl TrustManager {
    fn new() -> Self {
        Self {
            settings: HashMap::new(),
            session_cache: HashSet::new(),
        }
    }

    pub fn check_auto_approve(&self, file_path: &str) -> bool {
        if let Some(setting) = self.settings.get(file_path)
            && matches!(setting.mode, TrustMode::AutoTrust)
        {
            return true;
        }
        self.session_cache.contains(file_path)
    }

    pub fn update_trust(&mut self, file_path: String, mode: TrustMode) {
        let setting = TrustSetting { mode };

        match mode {
            TrustMode::AutoTrust | TrustMode::Always => {
                self.settings.insert(file_path, setting);
            }
            TrustMode::Session => {
                self.session_cache.insert(file_path);
            }
            TrustMode::Once => {}
        }
    }

    pub fn get_trust_mode(&self, file_path: &str) -> Option<TrustMode> {
        self.settings.get(file_path).map(|s| s.mode)
    }
}

impl Default for TrustManager {
    fn default() -> Self {
        Self::new()
    }
}
