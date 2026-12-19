use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tauri::Manager;

pub(crate) type Preferences = BTreeMap<String, String>;
const KEYS: &[&str] = &[
    "zapret_lang",
    "zapret.favorites",
    "zapret.lastStrategy",
    "zapret.closePref",
    "zapret.updateChecks.warp",
    "zapret.updateChecks.wiresock",
    "zapret_notified_updates_v1",
    "zapret.strategyNotes",
    "zapret.warpInstalled",
    "zapret.tunnelProvider",
    "zapret.wiresock.lastConnected",
];

pub(crate) fn path(app: &tauri::AppHandle, file: &str) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(file))
}
pub(crate) fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read(path) {
        Ok(data) => serde_json::from_slice(&data)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
pub(crate) fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("Missing data directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    temp.write_all(data).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
pub(crate) fn write_json<T: Serialize>(path: &Path, data: &T) -> Result<(), String> {
    atomic_write(
        path,
        &serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?,
    )
}
pub(crate) fn validate(data: &Preferences) -> Result<(), String> {
    if data
        .iter()
        .any(|(key, value)| !KEYS.contains(&key.as_str()) || value.len() > 256 * 1024)
    {
        return Err("Invalid application preferences".into());
    }
    Ok(())
}
#[tauri::command]
pub(crate) fn load_ui_preferences(app: tauri::AppHandle) -> Result<Option<Preferences>, String> {
    read_json(&path(&app, "ui-preferences.json")?)
}
#[tauri::command]
pub(crate) fn save_ui_preferences(
    app: tauri::AppHandle,
    changes: Preferences,
) -> Result<(), String> {
    validate(&changes)?;
    let path = path(&app, "ui-preferences.json")?;
    let mut preferences: Preferences = read_json(&path)?.unwrap_or_default();
    preferences.extend(changes);
    write_json(&path, &preferences)
}

#[derive(Serialize, Deserialize)]
struct WindowGeometry {
    x: i32,
    y: i32,
    width: f64,
    height: f64,
    maximized: bool,
}
fn geometry(app: &tauri::AppHandle) -> Option<WindowGeometry> {
    read_json(&path(app, "window-geometry.json").ok()?)
        .ok()
        .flatten()
}
pub(crate) fn restore_window(window: &tauri::WebviewWindow) -> tauri::Result<bool> {
    let Some(saved) = geometry(window.app_handle()) else {
        return Ok(false);
    };
    if !saved.width.is_finite()
        || !saved.height.is_finite()
        || saved.width <= 0.0
        || saved.height <= 0.0
    {
        return Ok(false);
    }
    let Some(monitor) = window
        .monitor_from_point(saved.x as f64, saved.y as f64)?
        .or(window.primary_monitor()?)
    else {
        return Ok(false);
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let config = &window.app_handle().config().app.windows[0];
    let min_w = config
        .min_width
        .unwrap_or(1.0)
        .min(area.size.width as f64 / scale);
    let min_h = config
        .min_height
        .unwrap_or(1.0)
        .min(area.size.height as f64 / scale);
    let w = (saved.width.clamp(min_w, area.size.width as f64 / scale) * scale).round() as u32;
    let h = (saved.height.clamp(min_h, area.size.height as f64 / scale) * scale).round() as u32;
    let x = saved.x.clamp(
        area.position.x,
        area.position.x + area.size.width.saturating_sub(w) as i32,
    );
    let y = saved.y.clamp(
        area.position.y,
        area.position.y + area.size.height.saturating_sub(h) as i32,
    );
    window.set_min_size(Some(tauri::LogicalSize::new(min_w, min_h)))?;
    window.set_position(tauri::PhysicalPosition::new(x, y))?;
    window.set_size(tauri::PhysicalSize::new(w, h))?;
    if saved.maximized {
        window.maximize()?;
    }
    Ok(true)
}
pub(crate) fn save_window(app: &tauri::AppHandle) -> Result<(), String> {
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    if window.is_minimized().map_err(|e| e.to_string())? {
        return Ok(());
    }
    let maximized = window.is_maximized().map_err(|e| e.to_string())?;
    let previous = geometry(app);
    let saved = if let (true, Some(previous)) = (maximized, previous) {
        WindowGeometry {
            maximized,
            ..previous
        }
    } else {
        let pos = window.outer_position().map_err(|e| e.to_string())?;
        let size = window.inner_size().map_err(|e| e.to_string())?;
        let scale = window.scale_factor().map_err(|e| e.to_string())?;
        WindowGeometry {
            x: pos.x,
            y: pos.y,
            width: size.width as f64 / scale,
            height: size.height as f64 / scale,
            maximized,
        }
    };
    write_json(&path(app, "window-geometry.json")?, &saved)
}
#[tauri::command]
pub(crate) fn remember_window_geometry(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_visible().map_err(|e| e.to_string())? {
            return save_window(&app);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_round_trip_and_allowlist() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ui-preferences.json");
        let mut data = Preferences::from([
            ("zapret_lang".into(), "ru".into()),
            ("zapret.closePref".into(), "tray".into()),
        ]);
        validate(&data).unwrap();
        write_json(&path, &data).unwrap();
        assert_eq!(read_json::<Preferences>(&path).unwrap().unwrap(), data);
        data.insert("not_a_preference".into(), "invalid".into());
        assert!(validate(&data).is_err());
    }
}
