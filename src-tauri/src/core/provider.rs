use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use super::CorePaths;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "algorithm", content = "value", rename_all = "lowercase")]
pub enum Checksum {
    Sha256(String),
    // Kept only to deserialize schema-v1 installation manifests created by
    // the former SourceForge updater. Managed channel artifacts never create it.
    Md5(String),
}

/// Download information without assumptions about a provider's hosting service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreArtifact {
    pub url: String,
    pub checksum: Checksum,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreRelease {
    pub provider: String,
    pub channel: String,
    pub version: String,
    pub min_ui_version: Option<semver::Version>,
    pub artifacts: Vec<CoreArtifact>,
}

impl CoreRelease {
    pub fn required_ui_update(&self, current: &semver::Version) -> Option<&semver::Version> {
        self.min_ui_version
            .as_ref()
            .filter(|minimum| current < *minimum)
    }

    pub fn ensure_ui_compatible(&self, current: &semver::Version) -> Result<(), String> {
        self.required_ui_update(current).map_or(Ok(()), |minimum| {
            Err(format!("core_requires_ui_update:{minimum}"))
        })
    }
}

/// Runtime values substituted into Flowseal's GameFilter placeholders.
///
/// Flowseal 1.10.3 stores these values independently, so retaining only the
/// mode would silently reset a user's selected port ranges during an update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameFilterSettings {
    pub mode: String,
    pub tcp_range: String,
    pub udp_range: String,
}

#[derive(Clone, Serialize)]
pub struct YouTubeWsStatus {
    pub mode: String,
    pub modes: Vec<String>,
}

/// Boundary between Tauri/core orchestration and an upstream core distribution.
pub trait CoreProvider: Send + Sync {
    fn provider_name(&self) -> &'static str;
    fn paths(&self) -> &CorePaths;
    fn ipset_url(&self) -> &'static str;
    fn winws_executable(&self) -> PathBuf;
    fn youtube_ws_status(&self) -> Option<YouTubeWsStatus>;
    fn set_youtube_ws_mode(&self, mode: &str) -> Result<(), String>;
    fn local_version(&self) -> String;
    fn is_installed(&self) -> bool;
    fn strategies(&self) -> Result<Vec<String>, String>;
    /// Lists strategies without importing or rewriting an installed package.
    fn strategies_readonly(&self) -> Result<Vec<String>, String> {
        self.strategies()
    }
    fn parse_strategy(
        &self,
        strategy: &str,
        game_filter: &GameFilterSettings,
    ) -> Result<String, String>;
    fn import_custom_strategy(&self, name: &str, content: &str) -> Result<(), String>;
    /// Validates provider-specific on-disk structure and returns its version and strategy count.
    fn validate_installation(&self) -> Result<(String, usize), String>;
    /// Removes provider source files that are no longer needed after a valid manifest exists.
    fn finalize_installation(&self) -> Result<(), String>;
}
