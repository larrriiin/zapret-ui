use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::Write, path::Path};
use tauri::Manager;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppearancePreferences {
    version: u32,
    preference: String,
    accents: BTreeMap<String, String>,
    secondary_accents: BTreeMap<String, String>,
    custom_themes: Vec<CustomTheme>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct CustomTheme {
    id: String,
    name: String,
    colors: BTreeMap<String, String>,
}

pub(crate) fn read_preferences(path: &Path) -> Result<Option<AppearancePreferences>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let preferences: AppearancePreferences =
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if preferences.version != 1 {
        return Err("Unsupported appearance preferences version".into());
    }
    Ok(Some(preferences))
}

pub(crate) fn validate_preferences(preferences: &AppearancePreferences) -> Result<(), String> {
    if preferences.version != 1 {
        return Err("Unsupported appearance preferences version".into());
    }
    let hex = |value: &str| {
        value.len() == 7
            && value.starts_with('#')
            && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    };
    if preferences.custom_themes.iter().any(|theme| {
        theme.id.is_empty()
            || theme.name.trim().is_empty()
            || theme.name.chars().count() > 64
            || ["primary", "secondary", "background", "panel", "text"]
                .iter()
                .any(|key| !theme.colors.get(*key).is_some_and(|value| hex(value)))
    }) || preferences
        .secondary_accents
        .values()
        .any(|value| !hex(value))
    {
        return Err("Invalid appearance preferences".into());
    }
    Ok(())
}

pub(crate) fn write_preferences(
    path: &Path,
    preferences: &AppearancePreferences,
) -> Result<(), String> {
    validate_preferences(preferences)?;
    let dir = path.parent().ok_or("Missing app data directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut temp, preferences).map_err(|e| e.to_string())?;
    temp.flush().map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub(crate) fn load_appearance_preferences(
    app: tauri::AppHandle,
) -> Result<Option<AppearancePreferences>, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    read_preferences(&dir.join("appearance.json"))
}

#[tauri::command]
pub(crate) fn save_appearance_preferences(
    app: tauri::AppHandle,
    preferences: AppearancePreferences,
) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    write_preferences(&dir.join("appearance.json"), &preferences)
}

#[derive(Serialize)]
pub(crate) struct WindowsPalette {
    background: String,
    foreground: String,
    accent: String,
    light1: String,
    light2: String,
    light3: String,
    dark1: String,
    dark2: String,
    dark3: String,
}

#[tauri::command]
pub(crate) fn get_windows_palette() -> Result<WindowsPalette, String> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let ui = UISettings::new().map_err(|e| e.to_string())?;
    let read = |kind| {
        ui.GetColorValue(kind)
            .map(|c| format!("#{:02x}{:02x}{:02x}", c.R, c.G, c.B))
            .map_err(|e| e.to_string())
    };
    Ok(WindowsPalette {
        background: read(UIColorType::Background)?,
        foreground: read(UIColorType::Foreground)?,
        accent: read(UIColorType::Accent)?,
        light1: read(UIColorType::AccentLight1)?,
        light2: read(UIColorType::AccentLight2)?,
        light3: read(UIColorType::AccentLight3)?,
        dark1: read(UIColorType::AccentDark1)?,
        dark2: read(UIColorType::AccentDark2)?,
        dark3: read(UIColorType::AccentDark3)?,
    })
}

const MAX_THEME_FILE: u64 = 64 * 1024;

#[tauri::command]
pub(crate) fn export_theme_file(content: String) -> Result<bool, String> {
    if content.len() as u64 > MAX_THEME_FILE {
        return Err("theme_file_invalid".into());
    }
    let path = rfd::FileDialog::new()
        .add_filter("ZAPRET UI theme (*.json)", &["json"])
        .set_file_name("zapret-ui-theme.json")
        .save_file();
    if let Some(path) = path {
        std::fs::write(path, content).map_err(|e| e.to_string())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[tauri::command]
pub(crate) fn import_theme_file() -> Result<Option<String>, String> {
    use std::io::Read;
    let Some(path) = rfd::FileDialog::new()
        .add_filter("ZAPRET UI theme (*.json)", &["json"])
        .pick_file()
    else {
        return Ok(None);
    };
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buffer = Vec::new();
    file.take(MAX_THEME_FILE + 1)
        .read_to_end(&mut buffer)
        .map_err(|e| e.to_string())?;
    if buffer.len() as u64 > MAX_THEME_FILE {
        return Err("theme_file_invalid".into());
    }
    String::from_utf8(buffer)
        .map(Some)
        .map_err(|_| "theme_file_invalid".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appearance_preferences_survive_reopening_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings").join("appearance.json");
        assert_eq!(read_preferences(&path).unwrap(), None);
        let mut preferences: AppearancePreferences = serde_json::from_value(serde_json::json!({
            "version": 1, "preference": "custom:example",
            "accents": {"graphite": "rose"}, "secondaryAccents": {"graphite": "#abcdef"},
            "customThemes": [{"id": "example", "name": "Evening", "colors": {
                "primary": "#b5abff", "secondary": "#ffca85", "background": "#15171c", "panel": "#282d38", "text": "#f5f5f5"
            }}]
        })).unwrap();
        write_preferences(&path, &preferences).unwrap();
        assert_eq!(
            read_preferences(&path).unwrap().as_ref(),
            Some(&preferences)
        );
        preferences.preference = "system".into();
        write_preferences(&path, &preferences).unwrap();
        assert_eq!(read_preferences(&path).unwrap(), Some(preferences));
    }
    #[test]
    fn windows_palette_is_readable() {
        let palette = get_windows_palette().unwrap();
        for color in [
            palette.background,
            palette.foreground,
            palette.accent,
            palette.light1,
            palette.dark1,
        ] {
            assert_eq!(color.len(), 7);
            assert!(color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit()));
        }
    }
}
