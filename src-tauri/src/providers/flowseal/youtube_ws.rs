use crate::core::YouTubeWsStatus;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub(crate) const SETTINGS_FILE: &str = "youtube_ws.enabled";
const DEFAULT_MODE: &str = "disabled";

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct YouTubeWs {
    modes: Vec<Mode>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
struct Mode {
    name: String,
    options: String,
    profile: String,
}

impl YouTubeWs {
    pub(super) fn from_service(script: &str) -> Result<Option<Self>, String> {
        // Read the Flowseal declarations as data. The service script is never run.
        let Some((_, section)) = script.split_once("\n:youtube_ws_status") else {
            return Ok(None);
        };
        let section = section
            .split("\n:youtube_ws_mode")
            .next()
            .unwrap_or(section);
        let setting = |name| {
            section.lines().find_map(|line| {
                let assignment = line.trim().strip_suffix('"')?;
                let (prefix, value) = assignment.split_once('=')?;
                (prefix == name && !value.is_empty()).then_some(value)
            })
        };
        let options = setting("set \"YoutubeWSOptions")
            .ok_or("Missing Flowseal YouTube WS options")?
            .replace("..\\lua\\", "%LUA%");
        let profile =
            setting("set \"YoutubeWSProfile").ok_or("Missing Flowseal YouTube WS profile")?;
        let modes: Vec<_> = section
            .lines()
            .filter_map(|line| {
                let declaration = line.trim().strip_prefix("call :youtube_ws_mode ")?;
                let fields = crate::split_arguments(declaration);
                let name = fields.first()?.clone();
                let (options, profile) = if name == DEFAULT_MODE {
                    (String::new(), String::new())
                } else {
                    let actions = fields.get(1)?;
                    let extra = fields.get(2).map(String::as_str).unwrap_or_default();
                    (
                        format!("{options} {extra}"),
                        profile.replace("%YoutubeWSActions%", actions),
                    )
                };
                Some(Mode {
                    name,
                    options,
                    profile,
                })
            })
            .collect();
        let settings = Self { modes };
        if !settings.valid() {
            return Err("Missing Flowseal YouTube WS disabled mode".into());
        }
        Ok(Some(settings))
    }

    fn selected(&self, path: &Path) -> &Mode {
        let stored = fs::read_to_string(path).ok();
        let name = stored
            .as_deref()
            .and_then(|value| value.trim().strip_prefix("mode="));
        name.and_then(|name| self.modes.iter().find(|mode| mode.name == name))
            .or_else(|| self.modes.iter().find(|mode| mode.name == DEFAULT_MODE))
            .expect("YouTube WS catalog includes its disabled mode")
    }

    pub(super) fn status(&self, path: &Path) -> YouTubeWsStatus {
        YouTubeWsStatus {
            mode: self.selected(path).name.clone(),
            modes: self.modes.iter().map(|mode| mode.name.clone()).collect(),
        }
    }

    pub(super) fn set_mode(&self, path: &Path, mode: &str) -> Result<(), String> {
        if !self.modes.iter().any(|entry| entry.name == mode) {
            return Err("invalid_youtube_ws_mode".into());
        }
        let temporary = path.with_extension("tmp");
        let result = fs::write(&temporary, format!("mode={mode}\r\n"))
            .and_then(|_| fs::rename(&temporary, path));
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result.map_err(|error| format!("Cannot save YouTube WS mode: {error}"))
    }

    pub(super) fn apply(&self, path: &Path, arguments: &str) -> String {
        let mode = self.selected(path);
        arguments
            .replace("%YoutubeWSOptions%", &mode.options)
            .replace("%YoutubeWSProfile%", &mode.profile)
    }

    pub(super) fn valid(&self) -> bool {
        self.modes.iter().any(|mode| mode.name == DEFAULT_MODE)
    }

    pub(super) fn validate_scripts(
        &self,
        validate: impl Fn(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        for mode in &self.modes {
            validate(&mode.options)?;
            validate(&mode.profile)?;
        }
        Ok(())
    }
}
