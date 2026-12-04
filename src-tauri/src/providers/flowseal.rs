use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    fs,
    path::{Path, PathBuf},
};

use crate::core::{CoreManifest, CorePaths, CoreProvider, GameFilterSettings, YouTubeWsStatus};
use crate::status_files::{self, FileStamp};

mod youtube_ws;
use youtube_ws::YouTubeWs;
pub(crate) use youtube_ws::SETTINGS_FILE as YOUTUBE_WS_SETTINGS_FILE;

const IPSET_URL: &str = "https://raw.githubusercontent.com/Flowseal/zapret-discord-youtube/refs/heads/main/.service/ipset-service.txt";
const STRATEGY_CATALOG_NAME: &str = "strategies.json";
const STRATEGY_CATALOG_BACKUP_NAME: &str = ".strategies.json.backup";
const CUSTOM_STRATEGIES_DIR: &str = "custom-strategies";
const STRATEGY_CATALOG_SCHEMA_VERSION: u32 = 3;
const CMD_ESCAPED_CATALOG_SCHEMA_VERSION: u32 = 2;
static STRATEGY_CATALOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static YOUTUBE_WS_STATUS: status_files::Cache<Option<YouTubeWsStatus>> =
    std::sync::Mutex::new(None);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct StrategyCatalog {
    schema_version: u32,
    strategies: Vec<StrategyCatalogEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    youtube_ws: Option<YouTubeWs>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct StrategyCatalogEntry {
    name: String,
    arguments: String,
    source: StrategySource,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum StrategySource {
    Flowseal,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Engine {
    Zapret1,
    Zapret2,
}

impl Engine {
    fn executable(self) -> &'static str {
        match self {
            Self::Zapret1 => "winws.exe",
            Self::Zapret2 => "winws2.exe",
        }
    }
}

pub struct FlowsealProvider {
    paths: CorePaths,
}

impl FlowsealProvider {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            paths: CorePaths::new(root),
        }
    }

    pub fn parse_local_version(content: &str) -> Result<String, String> {
        content
            .lines()
            .find_map(|line| {
                if line.to_ascii_lowercase().contains("local_version=") {
                    line.split_once('=')
                        .map(|(_, value)| value.trim().trim_matches('"').to_owned())
                } else {
                    None
                }
            })
            .filter(|version| !version.is_empty())
            .ok_or_else(|| "Err: No Version String Found".to_string())
    }

    /// BAT strategies are parsed without going through cmd.exe, so reproduce
    /// cmd's caret escaping for unquoted arguments before storing or launching
    /// them. For example, Flowseal writes `^!` to pass a literal `!` to winws.
    fn unescape_cmd_arguments(arguments: &str) -> String {
        let mut result = String::with_capacity(arguments.len());
        let mut chars = arguments.chars().peekable();
        let mut in_quotes = false;
        while let Some(character) = chars.next() {
            match character {
                '"' => {
                    in_quotes = !in_quotes;
                    result.push(character);
                }
                '^' if !in_quotes => match chars.next() {
                    Some(escaped) => result.push(escaped),
                    None => result.push(character),
                },
                _ => result.push(character),
            }
        }
        result
    }

    fn migrate_catalog(catalog: &mut StrategyCatalog) -> bool {
        if catalog.schema_version != CMD_ESCAPED_CATALOG_SCHEMA_VERSION {
            return false;
        }
        for strategy in &mut catalog.strategies {
            strategy.arguments = Self::unescape_cmd_arguments(&strategy.arguments);
        }
        catalog.schema_version = STRATEGY_CATALOG_SCHEMA_VERSION;
        true
    }

    fn extract_strategy(content: &str, strategy: &str) -> Result<(Engine, String), String> {
        let mut lines = content
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty());
        let (engine, first_line) = lines
            .find_map(|line| {
                let lower = line.to_ascii_lowercase();
                if lower.starts_with("::") || lower.starts_with("rem ") {
                    return None;
                }
                [Engine::Zapret1, Engine::Zapret2]
                    .into_iter()
                    .find_map(|engine| {
                        let executable = engine.executable();
                        let offset = lower.find(executable)? + executable.len();
                        let suffix = &line[offset..];
                        (suffix.starts_with('"') || suffix.starts_with(char::is_whitespace))
                            .then(|| (engine, suffix.strip_prefix('"').unwrap_or(suffix).trim()))
                    })
            })
            .ok_or_else(|| format!("No winws launch command in {strategy}.bat"))?;
        let mut command = String::new();
        for line in std::iter::once(first_line).chain(lines) {
            if let Some(rest) = line.strip_suffix('^') {
                command.push_str(rest.trim_end());
                command.push(' ');
            } else {
                command.push_str(line);
                break;
            }
        }
        let arguments = command.trim();
        if arguments.is_empty() {
            return Err(format!("No winws arguments in {strategy}.bat"));
        }
        Ok((engine, Self::unescape_cmd_arguments(arguments)))
    }

    fn engine(&self) -> Engine {
        if self
            .paths
            .bin_dir()
            .join(Engine::Zapret2.executable())
            .is_file()
        {
            Engine::Zapret2
        } else {
            Engine::Zapret1
        }
    }

    fn validate_custom_arguments(&self, engine: Engine, arguments: &str) -> Result<(), String> {
        if engine != Engine::Zapret2 {
            return Ok(());
        }
        for token in crate::split_arguments(arguments) {
            let (flag, value) = token.split_once('=').unwrap_or((&token, ""));
            let option = flag.trim_start_matches('-');
            let lua_option = flag.starts_with('-')
                && !option.is_empty()
                && (option.starts_with("lua") || "lua-init".starts_with(option));
            let allowed = match flag {
                "--lua-desync" => true,
                "--lua-init" => value
                    .strip_prefix("@%LUA%")
                    .is_some_and(|script| self.has_managed_lua(script)),
                _ => !lua_option,
            };
            if token.starts_with('@') || !allowed {
                return Err("strategy_import_error_lua".into());
            }
        }
        Ok(())
    }

    fn has_managed_lua(&self, name: &str) -> bool {
        name.ends_with(".lua")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            && self.paths.lua_dir().join(name).is_file()
    }

    fn validate_managed_lua(&self, arguments: &str) -> Result<(), String> {
        for token in crate::split_arguments(arguments) {
            if let Some(name) = token.strip_prefix("--lua-init=@%LUA%") {
                if !self.has_managed_lua(name) {
                    return Err(format!("Missing or invalid Flowseal Lua script: {name}"));
                }
            }
        }
        Ok(())
    }

    fn resolve_strategy_arguments(
        &self,
        arguments: &str,
        game_filter: &GameFilterSettings,
    ) -> String {
        let (gf, gftcp, gfudp) = match game_filter.mode.as_str() {
            "all" => (
                game_filter.tcp_range.as_str(),
                game_filter.tcp_range.as_str(),
                game_filter.udp_range.as_str(),
            ),
            "tcp" => (
                game_filter.tcp_range.as_str(),
                game_filter.tcp_range.as_str(),
                "12",
            ),
            "udp" => (
                game_filter.udp_range.as_str(),
                "12",
                game_filter.udp_range.as_str(),
            ),
            _ => ("12", "12", "12"),
        };
        let suffix = std::path::MAIN_SEPARATOR.to_string();
        let bin = self.paths.bin_dir().to_string_lossy().to_string() + &suffix;
        let lists = self.paths.lists_dir().to_string_lossy().to_string() + &suffix;
        let lua = self.paths.lua_dir().to_string_lossy().to_string() + &suffix;
        let root = self.paths.root().to_string_lossy().to_string() + &suffix;
        let lists_path = self.paths.lists_dir();
        let user_list = crate::ipset::USER_INCLUDE_FILE;
        let arguments = if lists_path.join(user_list).is_file()
            && fs::read_to_string(lists_path.join("ipset-all.txt")).is_ok_and(|text| {
                crate::ipset_mode(text.trim_start_matches('\u{feff}')) == "loaded"
            }) {
            arguments
                .split_whitespace()
                .map(|argument| {
                    if matches!(
                        argument,
                        "--ipset=\"%LISTS%ipset-all.txt\"" | "--ipset=%LISTS%ipset-all.txt"
                    ) {
                        format!("{argument} --ipset=\"%LISTS%{user_list}\"")
                    } else {
                        argument.to_owned()
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            arguments.to_owned()
        };
        arguments
            .split_whitespace()
            .map(|word| {
                if let Some(rest) = word.strip_prefix("\"@") {
                    format!("\"{}{}", root, rest)
                } else {
                    word.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
            .replace("%GameFilter%", gf)
            .replace("%GameFilterTCP%", gftcp)
            .replace("%GameFilterUDP%", gfudp)
            .replace("%BIN%", &bin)
            .replace("%LISTS%", &lists)
            .replace("%LUA%", &lua)
    }

    fn strategy_files(directory: &Path) -> Result<Vec<(String, PathBuf)>, String> {
        if !directory.is_dir() {
            return Ok(Vec::new());
        }
        let mut result = fs::read_dir(directory)
            .map_err(|e| format!("Failed to read strategies ({}): {e}", directory.display()))?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry.file_type().is_ok_and(|file_type| file_type.is_file())
                    && entry
                        .path()
                        .extension()
                        .and_then(|extension| extension.to_str())
                        .is_some_and(|extension| extension.eq_ignore_ascii_case("bat"))
            })
            .filter_map(|entry| {
                let path = entry.path();
                let name = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_owned)?;
                Some((name, path))
            })
            .collect::<Vec<_>>();
        result.sort_by(|(a, _), (b, _)| natural_compare(a, b));
        Ok(result)
    }

    fn upstream_strategy_files(&self) -> Result<Vec<(String, PathBuf)>, String> {
        Ok(Self::strategy_files(self.paths.root())?
            .into_iter()
            .filter(|(name, _)| !name.eq_ignore_ascii_case("service"))
            .collect())
    }

    fn custom_strategy_files(&self) -> Result<Vec<(String, PathBuf)>, String> {
        Self::strategy_files(&self.paths.root().join(CUSTOM_STRATEGIES_DIR))
    }

    fn catalog_path(&self) -> PathBuf {
        self.paths.root().join(STRATEGY_CATALOG_NAME)
    }

    fn youtube_ws_path(&self) -> PathBuf {
        self.paths.utils_dir().join(YOUTUBE_WS_SETTINGS_FILE)
    }

    fn strategy_names(catalog: StrategyCatalog) -> Vec<String> {
        catalog
            .strategies
            .iter()
            .filter(|entry| {
                entry.source == StrategySource::Custom
                    || !catalog.strategies.iter().any(|other| {
                        other.source == StrategySource::Custom
                            && other.name.eq_ignore_ascii_case(&entry.name)
                    })
            })
            .map(|entry| entry.name.clone())
            .collect()
    }

    fn upstream_service_script(&self) -> PathBuf {
        self.paths.root().join("service.bat")
    }

    fn upstream_test_script(&self) -> PathBuf {
        self.paths.utils_dir().join("test zapret.ps1")
    }

    fn version_from_upstream_service(&self) -> Result<String, String> {
        let path = self.upstream_service_script();
        let content = fs::read_to_string(&path).map_err(|e| {
            format!(
                "Cannot read upstream version source {}: {e}",
                path.display()
            )
        })?;
        Self::parse_local_version(&content)
            .map_err(|e| format!("Cannot determine Flowseal version: {e}"))
    }

    fn version_from_manifest(&self) -> Result<String, String> {
        let manifest = CoreManifest::read(self.paths.root())?;
        if manifest.provider != self.provider_name() {
            return Err(format!(
                "Core manifest provider mismatch: expected {}, found {}",
                self.provider_name(),
                manifest.provider
            ));
        }
        Ok(manifest.version)
    }

    fn build_catalog(
        &self,
        upstream_files: &[(String, PathBuf)],
    ) -> Result<StrategyCatalog, String> {
        let engine = self.engine();
        let mut catalog = if upstream_files.is_empty() && self.catalog_path().is_file() {
            let mut existing = self.read_catalog_file()?;
            Self::migrate_catalog(&mut existing);
            existing
                .strategies
                .retain(|entry| entry.source == StrategySource::Flowseal);
            existing
        } else {
            StrategyCatalog {
                schema_version: STRATEGY_CATALOG_SCHEMA_VERSION,
                strategies: Vec::new(),
                youtube_ws: None,
            }
        };
        if engine == Engine::Zapret2 && self.upstream_service_script().is_file() {
            let service = fs::read_to_string(self.upstream_service_script())
                .map_err(|e| format!("Cannot read Flowseal service settings: {e}"))?;
            catalog.youtube_ws = YouTubeWs::from_service(&service)?;
        }
        for (source, files) in [
            (StrategySource::Flowseal, upstream_files.to_vec()),
            (StrategySource::Custom, self.custom_strategy_files()?),
        ] {
            for (name, path) in files {
                let content = fs::read_to_string(&path)
                    .map_err(|e| format!("Не удалось прочитать {}: {e}", path.display()))?;
                let (strategy_engine, arguments) = Self::extract_strategy(&content, &name)?;
                if strategy_engine != engine {
                    if source == StrategySource::Custom {
                        continue;
                    }
                    return Err(format!(
                        "Strategy {name} requires {}",
                        strategy_engine.executable()
                    ));
                }
                if source == StrategySource::Custom
                    && self.validate_custom_arguments(engine, &arguments).is_err()
                {
                    continue;
                }
                let entry = StrategyCatalogEntry {
                    arguments,
                    name: name.clone(),
                    source,
                };
                catalog.strategies.push(entry);
            }
        }
        catalog
            .strategies
            .sort_by(|a, b| natural_compare(&a.name, &b.name));
        if engine == Engine::Zapret2 {
            if let Some(settings) = &catalog.youtube_ws {
                settings.validate_scripts(|arguments| self.validate_managed_lua(arguments))?;
            }
            for entry in catalog
                .strategies
                .iter()
                .filter(|entry| entry.source == StrategySource::Flowseal)
            {
                self.validate_managed_lua(&entry.arguments)?;
                if catalog.youtube_ws.is_none()
                    && (entry.arguments.contains("%YoutubeWSOptions%")
                        || entry.arguments.contains("%YoutubeWSProfile%"))
                {
                    return Err("Missing YouTube WS configuration for installed strategies".into());
                }
            }
        }
        Ok(catalog)
    }

    fn write_catalog(&self, catalog: &StrategyCatalog) -> Result<(), String> {
        let path = self.catalog_path();
        let backup = self.paths.root().join(STRATEGY_CATALOG_BACKUP_NAME);
        let temporary = self.paths.root().join(format!(
            "{STRATEGY_CATALOG_NAME}.tmp-{}",
            std::process::id()
        ));
        if temporary.exists() {
            fs::remove_file(&temporary)
                .map_err(|e| format!("Cannot clean temporary strategy catalog: {e}"))?;
        }
        if backup.exists() {
            if path.exists() {
                fs::remove_file(&backup)
                    .map_err(|e| format!("Cannot clean strategy catalog backup: {e}"))?;
            } else {
                fs::rename(&backup, &path)
                    .map_err(|e| format!("Cannot recover strategy catalog backup: {e}"))?;
            }
        }
        let data = serde_json::to_vec_pretty(catalog)
            .map_err(|e| format!("Cannot serialize strategy catalog: {e}"))?;
        fs::write(&temporary, data)
            .map_err(|e| format!("Cannot write temporary strategy catalog: {e}"))?;
        if path.exists() {
            fs::rename(&path, &backup)
                .map_err(|e| format!("Cannot prepare strategy catalog replacement: {e}"))?;
        }
        if let Err(error) = fs::rename(&temporary, &path) {
            let restore_error = if backup.exists() {
                fs::rename(&backup, &path).err()
            } else {
                None
            };
            let _ = fs::remove_file(&temporary);
            return match restore_error {
                Some(restore) => Err(format!(
                    "Cannot activate strategy catalog ({error}); cannot restore previous catalog: {restore}"
                )),
                None => Err(format!("Cannot activate strategy catalog: {error}")),
            };
        }
        if backup.exists() {
            if let Err(error) = fs::remove_file(&backup) {
                eprintln!("Cannot remove stale strategy catalog backup: {error}");
            }
        }
        Ok(())
    }

    fn recover_catalog_backup(&self) -> Result<(), String> {
        let path = self.catalog_path();
        let backup = self.paths.root().join(STRATEGY_CATALOG_BACKUP_NAME);
        if !backup.exists() {
            return Ok(());
        }
        if path.exists() {
            fs::remove_file(&backup)
                .map_err(|e| format!("Cannot clean strategy catalog backup: {e}"))
        } else {
            fs::rename(&backup, &path)
                .map_err(|e| format!("Cannot recover strategy catalog backup: {e}"))
        }
    }

    fn remove_upstream_strategy_files(
        &self,
        strategies: &[(String, PathBuf)],
    ) -> Result<(), String> {
        for (_, path) in strategies {
            fs::remove_file(path).map_err(|e| {
                format!(
                    "Cannot remove imported Flowseal strategy {}: {e}",
                    path.display()
                )
            })?;
        }
        Ok(())
    }

    fn read_catalog_file(&self) -> Result<StrategyCatalog, String> {
        self.read_catalog_from(&self.catalog_path())
    }

    fn read_catalog_from(&self, path: &Path) -> Result<StrategyCatalog, String> {
        let metadata =
            fs::metadata(path).map_err(|e| format!("Cannot inspect strategy catalog: {e}"))?;
        if metadata.len() > 4 * 1024 * 1024 {
            return Err("Strategy catalog exceeds the 4 MB size limit".to_string());
        }
        let data = fs::read(path).map_err(|e| format!("Cannot read strategy catalog: {e}"))?;
        let catalog: StrategyCatalog = serde_json::from_slice(&data)
            .map_err(|e| format!("Strategy catalog is corrupted: {e}"))?;
        if catalog.schema_version != STRATEGY_CATALOG_SCHEMA_VERSION
            && catalog.schema_version != CMD_ESCAPED_CATALOG_SCHEMA_VERSION
        {
            return Err(format!(
                "Unsupported strategy catalog schema version: {}",
                catalog.schema_version
            ));
        }
        if catalog
            .youtube_ws
            .as_ref()
            .is_some_and(|settings| !settings.valid())
        {
            return Err("Invalid YouTube WS strategy catalog".into());
        }
        for (index, entry) in catalog.strategies.iter().enumerate() {
            if entry.name.trim().is_empty() || entry.arguments.trim().is_empty() {
                return Err(format!("Strategy catalog entry {index} is incomplete"));
            }
            if catalog.strategies[..index].iter().any(|previous| {
                previous.source == entry.source && previous.name.eq_ignore_ascii_case(&entry.name)
            }) {
                return Err(format!(
                    "Strategy catalog contains duplicate name: {}",
                    entry.name
                ));
            }
        }
        Ok(catalog)
    }

    fn rebuild_catalog_locked(&self) -> Result<StrategyCatalog, String> {
        self.recover_catalog_backup()?;
        let upstream_files = self.upstream_strategy_files()?;
        let catalog = self.build_catalog(&upstream_files)?;
        self.write_catalog(&catalog)?;
        self.remove_upstream_strategy_files(&upstream_files)?;
        Ok(catalog)
    }

    fn rebuild_catalog(&self) -> Result<StrategyCatalog, String> {
        let _guard = STRATEGY_CATALOG_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.rebuild_catalog_locked()
    }

    fn read_catalog(&self) -> Result<StrategyCatalog, String> {
        let _guard = STRATEGY_CATALOG_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.recover_catalog_backup()?;
        match self.read_catalog_file() {
            Ok(mut catalog) => {
                if self.upstream_strategy_files()?.is_empty() {
                    if Self::migrate_catalog(&mut catalog) {
                        self.write_catalog(&catalog)?;
                    }
                    Ok(catalog)
                } else {
                    self.rebuild_catalog_locked()
                }
            }
            Err(error) => {
                if self.upstream_strategy_files()?.is_empty() {
                    Err(error)
                } else {
                    self.rebuild_catalog_locked()
                }
            }
        }
    }
}

impl CoreProvider for FlowsealProvider {
    fn provider_name(&self) -> &'static str {
        "flowseal"
    }
    fn paths(&self) -> &CorePaths {
        &self.paths
    }
    fn ipset_url(&self) -> &'static str {
        IPSET_URL
    }
    fn winws_executable(&self) -> PathBuf {
        self.paths.bin_dir().join(self.engine().executable())
    }
    fn youtube_ws_status(&self) -> Option<YouTubeWsStatus> {
        let catalog = self.catalog_path();
        let settings_path = self.youtube_ws_path();
        status_files::read(
            &YOUTUBE_WS_STATUS,
            || {
                Ok([
                    FileStamp::optional(&catalog)?,
                    FileStamp::optional(&settings_path)?,
                ]
                .into_iter()
                .flatten()
                .collect())
            },
            |_| {
                Ok(self
                    .read_catalog_file()
                    .ok()
                    .and_then(|catalog| catalog.youtube_ws)
                    .map(|settings| settings.status(&settings_path)))
            },
        )
        .ok()
        .flatten()
    }
    fn set_youtube_ws_mode(&self, mode: &str) -> Result<(), String> {
        let settings = self
            .read_catalog()?
            .youtube_ws
            .ok_or("youtube_ws_unavailable")?;
        crate::privileges::writable(self.paths.utils_dir().as_path())?;
        settings.set_mode(&self.youtube_ws_path(), mode)
    }
    fn local_version(&self) -> String {
        self.version_from_manifest()
            .or_else(|_| self.version_from_upstream_service())
            .unwrap_or_else(|e| format!("Err: {e}"))
    }
    fn is_installed(&self) -> bool {
        let runtime_ready = self.winws_executable().is_file() && self.catalog_path().is_file();
        let managed = self.version_from_manifest().is_ok() && runtime_ready;
        let legacy = self.upstream_service_script().is_file() && self.winws_executable().is_file();
        self.paths.root().is_dir() && (managed || legacy)
    }
    fn strategies(&self) -> Result<Vec<String>, String> {
        self.read_catalog().map(Self::strategy_names)
    }
    fn strategies_readonly(&self) -> Result<Vec<String>, String> {
        let _guard = STRATEGY_CATALOG_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let upstream = self.upstream_strategy_files()?;
        let mut catalog = if !upstream.is_empty() {
            self.build_catalog(&upstream)?
        } else if self.catalog_path().is_file() {
            self.read_catalog_file()?
        } else {
            self.read_catalog_from(&self.paths.root().join(STRATEGY_CATALOG_BACKUP_NAME))?
        };
        Self::migrate_catalog(&mut catalog);
        Ok(Self::strategy_names(catalog))
    }
    fn parse_strategy(
        &self,
        strategy: &str,
        game_filter: &GameFilterSettings,
    ) -> Result<String, String> {
        let catalog = self.read_catalog()?;
        let entry = catalog
            .strategies
            .iter()
            .filter(|entry| entry.name.eq_ignore_ascii_case(strategy))
            .max_by_key(|entry| entry.source == StrategySource::Custom)
            .ok_or_else(|| format!("Стратегия не найдена в каталоге: {strategy}"))?;
        let args = match &catalog.youtube_ws {
            Some(settings) => settings.apply(&self.youtube_ws_path(), &entry.arguments),
            None => entry.arguments.clone(),
        };
        if args.contains("%YoutubeWSOptions%") || args.contains("%YoutubeWSProfile%") {
            return Err("Missing YouTube WS configuration for this strategy".into());
        }
        Ok(self.resolve_strategy_arguments(&args, game_filter))
    }
    fn import_custom_strategy(&self, name: &str, content: &str) -> Result<(), String> {
        if content.is_empty() || content.len() > 256 * 1024 || content.contains('\0') {
            return Err("strategy_import_error_invalid_content".to_string());
        }
        if name.eq_ignore_ascii_case("service") {
            return Err("strategy_import_error_reserved_name".to_string());
        }
        let (engine, arguments) = Self::extract_strategy(content, name)
            .map_err(|_| "strategy_import_error_parse".to_string())?;
        if engine != self.engine() {
            return Err("strategy_import_error_engine".into());
        }
        self.validate_custom_arguments(engine, &arguments)?;

        let directory = self.paths.root().join(CUSTOM_STRATEGIES_DIR);
        fs::create_dir_all(&directory).map_err(|e| format!("strategy_import_error_write: {e}"))?;
        let path = directory.join(format!("{name}.bat"));
        if path.exists() {
            return Err("strategy_import_error_exists".to_string());
        }
        let temporary = directory.join(format!(".{name}.tmp-{}", std::process::id()));
        fs::write(&temporary, content).map_err(|e| format!("strategy_import_error_write: {e}"))?;
        if let Err(error) = fs::rename(&temporary, &path) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("strategy_import_error_write: {error}"));
        }
        if let Err(error) = self.rebuild_catalog() {
            let _ = fs::remove_file(&path);
            return Err(format!("strategy_import_error_catalog: {error}"));
        }
        Ok(())
    }
    fn validate_installation(&self) -> Result<(String, usize), String> {
        let root = self.paths.root();
        if !root.is_dir() {
            return Err(format!(
                "Unexpected archive structure: {} is not a directory",
                root.display()
            ));
        }
        let path = self.winws_executable();
        if !path.is_file() {
            return Err(format!("Missing required file: {}", path.display()));
        }
        for path in [self.paths.lists_dir(), self.paths.utils_dir()] {
            if !path.is_dir() {
                return Err(format!("Missing required directory: {}", path.display()));
            }
        }
        let windivert = self.paths.bin_dir().join("WinDivert.dll");
        let windivert64 = self.paths.bin_dir().join("WinDivert64.sys");
        for path in [windivert, windivert64] {
            if !path.is_file() {
                return Err(format!("Missing required file: {}", path.display()));
            }
        }
        let upstream_strategies = self.upstream_strategy_files()?;
        for (strategy, path) in &upstream_strategies {
            let content = fs::read_to_string(path)
                .map_err(|e| format!("Cannot read strategy {strategy}: {e}"))?;
            Self::extract_strategy(&content, strategy)
                .map_err(|e| format!("Strategy {strategy} cannot be parsed: {e}"))?;
        }
        // A downloaded or legacy Flowseal package still carries service.bat.
        // Once it has been imported, the manifest is the authoritative version source.
        let version = if self.upstream_service_script().is_file() {
            self.version_from_upstream_service()?
        } else {
            self.version_from_manifest()?
        };
        let catalog = self.rebuild_catalog()?;
        let flowseal_count = catalog
            .strategies
            .iter()
            .filter(|entry| entry.source == StrategySource::Flowseal)
            .count();
        if flowseal_count == 0 {
            return Err("No Flowseal strategies found in strategy catalog".to_string());
        }
        Ok((version, flowseal_count))
    }

    fn finalize_installation(&self) -> Result<(), String> {
        // Never remove the only upstream version source until a readable manifest
        // for this provider has been committed successfully.
        let manifest_version = self.version_from_manifest()?;
        let path = self.upstream_service_script();
        if path.is_file() {
            let upstream_version = self.version_from_upstream_service()?;
            if upstream_version != manifest_version {
                return Err(format!(
                    "Flowseal version mismatch before cleanup: manifest has {manifest_version}, service.bat has {upstream_version}"
                ));
            }
            fs::remove_file(&path).map_err(|e| {
                format!(
                    "Cannot remove imported upstream service script {}: {e}",
                    path.display()
                )
            })?;
        }
        let test_script = self.upstream_test_script();
        if test_script.is_file() {
            fs::remove_file(&test_script).map_err(|e| {
                format!(
                    "Cannot remove imported upstream test script {}: {e}",
                    test_script.display()
                )
            })?;
        }
        Ok(())
    }
}

fn natural_compare(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek(), b.peek()) {
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let an: String = std::iter::from_fn(|| a.next_if(|c| c.is_ascii_digit())).collect();
                let bn: String = std::iter::from_fn(|| b.next_if(|c| c.is_ascii_digit())).collect();
                let ord = an
                    .trim_start_matches('0')
                    .len()
                    .cmp(&bn.trim_start_matches('0').len())
                    .then_with(|| an.cmp(&bn));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), Some(_)) => {
                let ord = a.next().cmp(&b.next());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            _ => return a.next().cmp(&b.next()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn temp() -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let p =
            std::env::temp_dir().join(format!("zapret-provider-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&p).expect("temp");
        p
    }

    #[test]
    fn parses_local_version() {
        assert_eq!(
            FlowsealProvider::parse_local_version("set LOCAL_VERSION=1.2\n").as_deref(),
            Ok("1.2")
        );
        assert!(FlowsealProvider::parse_local_version("echo no").is_err());
        assert!(FlowsealProvider::parse_local_version("local_version=\"\"").is_err());
    }
    #[test]
    fn finds_and_naturally_sorts_strategies() {
        let root = temp();
        for n in ["ALT11.bat", "service.bat", "ALT2.bat"] {
            let content = if n == "service.bat" {
                "set local_version=1\n"
            } else {
                "\"%BIN%winws.exe\" --wf-tcp=80\n"
            };
            std::fs::write(root.join(n), content).expect("write");
        }
        std::fs::write(
            root.join(STRATEGY_CATALOG_NAME),
            serde_json::to_vec(&StrategyCatalog {
                schema_version: 1,
                strategies: Vec::new(),
                youtube_ws: None,
            })
            .unwrap(),
        )
        .expect("legacy catalog");
        let p = FlowsealProvider::new(&root);
        let before = std::fs::read(root.join(STRATEGY_CATALOG_NAME)).unwrap();
        assert_eq!(p.strategies_readonly().unwrap(), ["ALT2", "ALT11"]);
        assert_eq!(
            std::fs::read(root.join(STRATEGY_CATALOG_NAME)).unwrap(),
            before
        );
        assert!(root.join("ALT2.bat").is_file());
        assert!(root.join("ALT11.bat").is_file());
        assert_eq!(p.strategies().expect("strategies"), ["ALT2", "ALT11"]);
        assert!(root.join(STRATEGY_CATALOG_NAME).is_file());
        assert!(!root.join("ALT2.bat").exists());
        assert!(!root.join("ALT11.bat").exists());
        assert!(root.join("service.bat").is_file());
        assert_eq!(
            p.read_catalog_file().unwrap().schema_version,
            STRATEGY_CATALOG_SCHEMA_VERSION
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn recovers_catalog_backup_without_flowseal_bat_files() {
        let root = temp();
        let catalog = StrategyCatalog {
            schema_version: STRATEGY_CATALOG_SCHEMA_VERSION,
            youtube_ws: None,
            strategies: vec![StrategyCatalogEntry {
                name: "general".to_string(),
                arguments: "--wf-tcp=80".to_string(),
                source: StrategySource::Flowseal,
            }],
        };
        std::fs::write(
            root.join(STRATEGY_CATALOG_BACKUP_NAME),
            serde_json::to_vec(&catalog).unwrap(),
        )
        .expect("backup catalog");
        let provider = FlowsealProvider::new(&root);

        assert_eq!(provider.strategies().unwrap(), ["general"]);
        assert!(root.join(STRATEGY_CATALOG_NAME).is_file());
        assert!(!root.join(STRATEGY_CATALOG_BACKUP_NAME).exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn imports_custom_strategy_and_runs_it_from_catalog() {
        let root = temp();
        std::fs::write(root.join("general.bat"), "\"%BIN%winws.exe\" --wf-tcp=80\n")
            .expect("upstream strategy");
        let provider = FlowsealProvider::new(&root);
        provider
            .import_custom_strategy(
                "My strategy",
                "\"%BIN%winws.exe\" --filter-udp=%GameFilterUDP% --hostlist=\"%LISTS%list.txt\"\n",
            )
            .expect("import custom strategy");

        assert_eq!(
            provider.strategies().expect("catalog"),
            ["My strategy", "general"]
        );
        let custom_path = root.join(CUSTOM_STRATEGIES_DIR).join("My strategy.bat");
        assert!(custom_path.is_file());
        std::fs::remove_file(custom_path).expect("remove source after catalog generation");
        let arguments = provider
            .parse_strategy(
                "My strategy",
                &GameFilterSettings {
                    mode: "udp".into(),
                    tcp_range: "1024-65535".into(),
                    udp_range: "2000-3000".into(),
                },
            )
            .expect("parse catalog entry");
        assert!(arguments.contains("--filter-udp=2000-3000"));
        assert!(arguments.contains("lists"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_duplicate_and_unparseable_custom_strategies() {
        let root = temp();
        let provider = FlowsealProvider::new(&root);
        assert_eq!(
            provider.import_custom_strategy("broken", "echo nothing"),
            Err("strategy_import_error_parse".to_string())
        );
        provider
            .import_custom_strategy("custom", "winws.exe --wf-tcp=80")
            .expect("first import");
        assert_eq!(
            provider.import_custom_strategy("custom", "winws.exe --wf-tcp=443"),
            Err("strategy_import_error_exists".to_string())
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn keeps_service_source_when_manifest_version_does_not_match() {
        let root = temp();
        std::fs::write(root.join("service.bat"), "set local_version=1.0.0\n").unwrap();
        CoreManifest::new("flowseal".into(), "2.0.0".into(), None, None, 1, false)
            .write_atomic(&root)
            .unwrap();
        let provider = FlowsealProvider::new(&root);

        assert!(provider.finalize_installation().is_err());
        assert!(root.join("service.bat").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn parses_multiline_strategy_and_variables() {
        let p = FlowsealProvider::new("core");
        let (_, template) = FlowsealProvider::extract_strategy("\"%BIN%winws.exe\" --filter-tcp=%GameFilterTCP% ^\n --hostlist=\"%LISTS%list.txt\" --fake=^! --literal-caret=^^ --quoted=\"^!\" --fake-file=\"@bin\\fake.bin\"", "ALT").expect("parse");
        let args = p.resolve_strategy_arguments(
            &template,
            &GameFilterSettings {
                mode: "tcp".into(),
                tcp_range: "3000-4000".into(),
                udp_range: "5000-6000".into(),
            },
        );
        assert!(args.contains("3000-4000"));
        assert!(args.contains("core"));
        assert!(args.contains("--fake=!"));
        assert!(args.contains("--literal-caret=^"));
        assert!(args.contains("--quoted=\"^!\""));
        assert!(!args.contains("--fake=^!"));
        assert!(FlowsealProvider::extract_strategy("echo no", "ALT").is_err());
    }

    #[test]
    fn zapret2_import_resolves_lua_and_youtube_ws_and_preserves_legacy_strategies() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Flowseal  2.0");
        let provider = FlowsealProvider::new(&root);
        for folder in ["bin", "lua", "utils", "lists", CUSTOM_STRATEGIES_DIR] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in [
            "bin/winws2.exe",
            "bin/WinDivert.dll",
            "bin/WinDivert64.sys",
            "lua/blobs.lua",
            "lua/zapret-lib.lua",
            "lua/zapret-antidpi.lua",
            "lua/wssize-compensate.lua",
            "lua/wssize-retry.lua",
        ] {
            fs::write(root.join(file), "fixture").unwrap();
        }
        fs::write(
            root.join("service.bat"),
            r#"set "LOCAL_VERSION=2.0.0"
:youtube_ws_status
if not exist "%YoutubeWSFile%" set "YoutubeWSRequestedMode=ws-disorder"
call :youtube_ws_mode disabled
call :youtube_ws_mode ws-disorder "--lua-desync=example"
set "YoutubeWSOptions=--lua-init=@"..\lua\wssize-retry.lua""
set "YoutubeWSProfile=--name=GooglevideoWS %YoutubeWSActions% --new"
:youtube_ws_mode
"#,
        )
        .unwrap();
        fs::write(root.join("general.bat"), r#"start "zapret" /min "%BIN%winws2.exe" --wf-tcp-out=443,%GameFilterTCP% %YoutubeWSOptions% ^

--lua-init=@"%LUA%blobs.lua" ^

%YoutubeWSProfile% ^
--filter-tcp=443 --lua-desync=main
"#).unwrap();
        let legacy = root.join(CUSTOM_STRATEGIES_DIR).join("general.bat");
        fs::write(&legacy, "winws.exe --wf-tcp=80").unwrap();

        assert_eq!(
            provider.validate_installation().unwrap(),
            ("2.0.0".into(), 1)
        );
        assert_eq!(provider.strategies().unwrap(), ["general"]);
        assert!(legacy.is_file());
        let game_filter = GameFilterSettings {
            mode: "tcp".into(),
            tcp_range: "4000-5000".into(),
            udp_range: "7000-8000".into(),
        };
        // A catalog imported by an earlier build may still carry Flowseal's default.
        let catalog_path = provider.catalog_path();
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&fs::read(&catalog_path).unwrap()).unwrap();
        catalog["youtubeWs"]["default_mode"] = "ws-disorder".into();
        fs::write(&catalog_path, serde_json::to_vec(&catalog).unwrap()).unwrap();

        assert_eq!(provider.youtube_ws_status().unwrap().mode, "disabled");
        let default_args = provider.parse_strategy("general", &game_filter).unwrap();
        assert!(!default_args.contains("GooglevideoWS"));
        assert!(!default_args.contains("wssize-retry.lua"));

        provider.set_youtube_ws_mode("ws-disorder").unwrap();
        assert_eq!(provider.youtube_ws_status().unwrap().mode, "ws-disorder");
        let args =
            crate::split_arguments(&provider.parse_strategy("general", &game_filter).unwrap());
        assert!(args.contains(&"--wf-tcp-out=443,4000-5000".into()));
        assert!(args.contains(&format!(
            "--lua-init=@{}",
            root.join("lua").join("blobs.lua").display()
        )));
        assert!(args.iter().any(|arg| arg.ends_with("wssize-retry.lua")));
        assert!(args.contains(&"--lua-desync=example".into()));
        assert!(args.contains(&"--lua-desync=main".into()));
        assert!(args.iter().all(|arg| !arg.contains('%')));

        provider.set_youtube_ws_mode("disabled").unwrap();
        assert_eq!(provider.youtube_ws_status().unwrap().mode, "disabled");
        let args = provider.parse_strategy("general", &game_filter).unwrap();
        assert!(!args.contains("GooglevideoWS"));
        assert!(args.contains("--lua-desync=main"));
        assert!(provider.set_youtube_ws_mode("unknown").is_err());
        assert_eq!(
            provider.import_custom_strategy("legacy", "winws.exe --wf-tcp=80"),
            Err("strategy_import_error_engine".into())
        );
        assert_eq!(
            provider.import_custom_strategy("inline", "winws2.exe --lua-init=example"),
            Err("strategy_import_error_lua".into())
        );
        provider.import_custom_strategy("custom", r#"winws2.exe --wf-tcp-out=443 --lua-init=@"%LUA%zapret-lib.lua" --lua-desync=example"#).unwrap();
        assert!(provider.strategies().unwrap().contains(&"custom".into()));
    }

    #[test]
    #[ignore = "requires an extracted official Flowseal 2.x package in ZAPRET_FLOWSEAL_TEST_DIR"]
    fn validates_official_zapret2_strategies() {
        let package = std::env::var_os("ZAPRET_FLOWSEAL_TEST_DIR").unwrap();
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Flowseal 2");
        fs::create_dir(&root).unwrap();
        crate::copy_dir_contents(Path::new(&package), &root).unwrap();
        let provider = FlowsealProvider::new(&root);
        let (version, count) = provider.validate_installation().unwrap();
        let game_filter = GameFilterSettings {
            mode: "all".into(),
            tcp_range: "1024-65535".into(),
            udp_range: "1024-65535".into(),
        };
        let strategies = provider.strategies().unwrap();
        assert_eq!(strategies.len(), count);
        let youtube_ws = provider.youtube_ws_status().unwrap();
        assert_eq!(youtube_ws.mode, "disabled");
        let modes = youtube_ws.modes;
        for mode in &modes {
            provider.set_youtube_ws_mode(mode).unwrap();
            for strategy in &strategies {
                let arguments = provider.parse_strategy(strategy, &game_filter).unwrap();
                let tokens = crate::split_arguments(&arguments);
                assert!(
                    tokens.iter().all(|arg| !arg.contains('%')),
                    "{strategy}: {arguments}"
                );
                for token in &tokens {
                    if let Some(script) = token.strip_prefix("--lua-init=@") {
                        assert!(Path::new(script).is_file(), "{strategy}: missing {script}");
                    }
                }
                assert!(
                    tokens.iter().any(|arg| arg.starts_with("--lua-desync=")),
                    "{strategy}"
                );
                assert_eq!(
                    tokens.iter().any(|arg| arg == "--name=GooglevideoWS"),
                    mode != "disabled",
                    "{strategy}"
                );
            }
        }
        println!(
            "Flowseal {version}: {count} strategies across {} YouTube WS modes",
            modes.len()
        );
    }

    #[test]
    fn migrates_cmd_escaped_catalog_arguments_exactly_once() {
        let mut catalog = StrategyCatalog {
            schema_version: CMD_ESCAPED_CATALOG_SCHEMA_VERSION,
            youtube_ws: None,
            strategies: vec![StrategyCatalogEntry {
                name: "general (FAKE TLS AUTO)".to_string(),
                arguments: "--fake=^! --literal-caret=^^ --quoted=\"^!\"".to_string(),
                source: StrategySource::Flowseal,
            }],
        };

        assert!(FlowsealProvider::migrate_catalog(&mut catalog));
        assert_eq!(catalog.schema_version, STRATEGY_CATALOG_SCHEMA_VERSION);
        assert_eq!(
            catalog.strategies[0].arguments,
            "--fake=! --literal-caret=^ --quoted=\"^!\""
        );
        assert!(!FlowsealProvider::migrate_catalog(&mut catalog));
        assert_eq!(
            catalog.strategies[0].arguments,
            "--fake=! --literal-caret=^ --quoted=\"^!\""
        );
    }

    #[test]
    fn attaches_the_user_ipset_to_each_upstream_ipset_only_in_list_mode() {
        let root = tempfile::tempdir().unwrap();
        let provider = FlowsealProvider::new(root.path());
        let lists = provider.paths.lists_dir();
        fs::create_dir_all(&lists).unwrap();
        fs::write(
            lists.join(crate::ipset::USER_INCLUDE_FILE),
            "192.0.2.1/32\n",
        )
        .unwrap();
        let upstream = lists.join("ipset-all.txt");
        let args = "--ipset=\"%LISTS%ipset-all.txt\" --new --ipset=%LISTS%ipset-all.txt --new --ipset-exclude=\"%LISTS%ipset-all.txt\"";
        for (list, expected) in [("198.51.100.0/24\n", 2), ("203.0.113.113/32\n", 0), ("", 0)] {
            fs::write(&upstream, list).unwrap();
            let resolved = provider.resolve_strategy_arguments(
                args,
                &GameFilterSettings {
                    mode: "disabled".into(),
                    tcp_range: "12".into(),
                    udp_range: "12".into(),
                },
            );
            assert_eq!(
                resolved.matches(crate::ipset::USER_INCLUDE_FILE).count(),
                expected
            );
        }
    }
}
