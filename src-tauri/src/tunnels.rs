//! One startup choice for both clients, independent of the visible Home tab.
use crate::{
    privileges,
    providers::{warp, wiresock},
    MutexExt,
};
use serde::{Deserialize, Serialize};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex,
};
use tauri::{Emitter, Manager};

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Client {
    #[default]
    Warp,
    WireSock,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Preferences {
    selected: Option<Client>,
    startup: Option<Client>,
    profile: Option<String>,
}

impl Preferences {
    fn validate(&self) -> Result<(), &'static str> {
        if self.startup == Some(Client::WireSock) {
            if !self
                .profile
                .as_deref()
                .is_some_and(wiresock::valid_profile_name)
            {
                return Err("wiresock_profile_missing");
            }
        } else if self.profile.is_some() {
            return Err("warp_preferences_error");
        }
        Ok(())
    }
}

#[derive(Default, Serialize)]
pub(crate) struct Settings {
    preferences: Preferences,
    startup_error: Option<String>,
}

pub(crate) type Store = Mutex<Settings>;
static DISCONNECT_ON_SHUTDOWN: AtomicBool = AtomicBool::new(false);

fn path(app: &tauri::AppHandle) -> Result<std::path::PathBuf, &'static str> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|_| "warp_preferences_error")?
        .join("tunnels.json"))
}

pub(crate) fn initialize(app: &tauri::AppHandle) {
    let load = || -> Result<Preferences, &'static str> {
        let path = path(app)?;
        if !path.exists() {
            return Ok(Preferences::default());
        }
        let preferences: Preferences =
            serde_json::from_slice(&std::fs::read(path).map_err(|_| "warp_preferences_error")?)
                .map_err(|_| "warp_preferences_error")?;
        preferences.validate()?;
        Ok(preferences)
    };
    let mut settings = Settings::default();
    match load() {
        Ok(preferences) => settings.preferences = preferences,
        Err(error) => settings.startup_error = Some(error.into()),
    }
    DISCONNECT_ON_SHUTDOWN.store(
        settings.preferences.startup != Some(Client::Warp),
        Ordering::Release,
    );
    app.manage(Mutex::new(settings));
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window("main") {
        if let Ok(hwnd) = window.hwnd() {
            // Called from setup on the window thread. The subclass owns no user data.
            if unsafe {
                windows_sys::Win32::UI::Shell::SetWindowSubclass(hwnd.0, Some(session_proc), 1, 0)
            } == 0
            {
                eprintln!("Failed to register WARP session shutdown handler");
            }
        }
    }
}

#[tauri::command]
pub(crate) fn save_tunnel_preferences(
    app: tauri::AppHandle,
    preferences: Preferences,
) -> Result<(), &'static str> {
    preferences.validate()?;
    let store = app.state::<Store>();
    let mut settings = store.lock_unpoisoned();
    let path = path(&app)?;
    let tmp = path.with_extension("tmp");
    let bytes = serde_json::to_vec_pretty(&preferences).map_err(|_| "warp_preferences_error")?;
    std::fs::create_dir_all(path.parent().unwrap())
        .and_then(|_| std::fs::write(&tmp, bytes))
        .and_then(|_| std::fs::rename(tmp, path))
        .map_err(|_| "warp_preferences_error")?;
    DISCONNECT_ON_SHUTDOWN.store(preferences.startup != Some(Client::Warp), Ordering::Release);
    settings.preferences = preferences;
    settings.startup_error = None;
    Ok(())
}

pub(crate) fn start(app: &tauri::AppHandle) {
    // An elevation handoff resumes its own routing and automation state.
    if privileges::elevation_context().is_some() {
        return;
    }
    let store = app.state::<Store>();
    let prefs = store.lock_unpoisoned().preferences.clone();
    let result = match prefs.startup {
        None => return,
        Some(Client::WireSock) => tauri::async_runtime::block_on(wiresock::activate_profile(
            app,
            prefs.profile.as_deref().unwrap_or_default(),
        ))
        .map_err(str::to_owned),
        Some(Client::Warp) => tauri::async_runtime::block_on(warp::connect_at_startup()),
    };
    if let Err(error) = result {
        store.lock_unpoisoned().startup_error = Some(error.clone());
        let _ = app.emit("tunnel-startup-error", error);
    }
}

#[cfg(windows)]
unsafe extern "system" fn session_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    id: usize,
    _: usize,
) -> isize {
    use windows_sys::Win32::UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass},
        WindowsAndMessaging::{ENDSESSION_CLOSEAPP, WM_ENDSESSION, WM_NCDESTROY},
    };
    // Only a confirmed Windows session end, never minimize, app updates or cancelled shutdown.
    if msg == WM_ENDSESSION
        && wparam != 0
        && lparam as u32 & ENDSESSION_CLOSEAPP == 0
        && DISCONNECT_ON_SHUTDOWN.load(Ordering::Acquire)
    {
        let _ = std::panic::catch_unwind(warp::disconnect_at_shutdown);
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(session_proc), id);
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_is_optional_and_independent_of_the_visible_tab() {
        let prefs: Preferences =
            serde_json::from_str(r#"{"selected":"warp","startup":"wiresock","profile":"Home"}"#)
                .unwrap();
        assert_eq!(prefs.selected, Some(Client::Warp));
        assert_eq!(prefs.startup, Some(Client::WireSock));
        assert!(prefs.validate().is_ok());
        assert!(Preferences::default().startup.is_none());
        assert!(Preferences {
            profile: None,
            ..prefs.clone()
        }
        .validate()
        .is_err());
        assert!(Preferences {
            startup: Some(Client::Warp),
            ..prefs
        }
        .validate()
        .is_err());
    }
}
