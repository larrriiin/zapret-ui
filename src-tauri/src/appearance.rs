use serde::Serialize;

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
