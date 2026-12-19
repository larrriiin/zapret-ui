use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, MutexGuard};

/// Acquire `Mutex` access without panicking when the mutex is poisoned. If a
/// previous holder panicked the data is still well-formed for our use-cases
/// (mostly `Option<...>` state in `AppState`), so recovering is strictly
/// better than bringing the whole tray/UI thread down with an unwrap.
trait MutexExt<T> {
    fn lock_unpoisoned(&self) -> MutexGuard<'_, T>;
}
impl<T> MutexExt<T> for Mutex<T> {
    fn lock_unpoisoned(&self) -> MutexGuard<'_, T> {
        match self.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}
use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::Emitter;
use tauri::Manager;
use tauri::State;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use std::sync::atomic::{AtomicBool, Ordering};
use tauri_plugin_notification::NotificationExt;

mod appearance;
mod ui_preferences;
mod automations;
mod core;
mod diagnostic_probes;
#[cfg(windows)]
mod elevation;
mod hosts;
mod ipset;
mod owned_process;
mod privileges;
mod providers;
mod status_files;
mod strategy_test;
mod telegram;
mod traffic_monitor;
mod tunnels;
#[cfg(windows)]
mod windows_processes;
#[cfg(windows)]
mod windows_services;
use core::{
    compare_versions, resolve_stable, Checksum, CoreInstallation, CoreInstallationState,
    CoreManager, CoreUpdateStatus, GameFilterSettings,
};
use traffic_monitor::{TrafficMonitor, TrafficSnapshot};

const CREATE_NO_WINDOW: u32 = 0x08000000;
const ELEVATED_PS_LAUNCH_COMMAND: &str = "$ErrorActionPreference = 'Stop'; $process = Start-Process -FilePath powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList @('-NoProfile','-WindowStyle','Hidden','-EncodedCommand',$env:ZAPRET_PS_PAYLOAD); exit $process.ExitCode";
const GITHUB_USER_AGENT: &str = "zapret-ui-updater";
static CORE_OPERATION_ACTIVE: AtomicBool = AtomicBool::new(false);
static EXIT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

struct CoreOperationGuard;

impl CoreOperationGuard {
    fn acquire() -> Result<Self, String> {
        CORE_OPERATION_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                "Another core update or rollback operation is already in progress".to_string()
            })?;
        Ok(Self)
    }
}

impl Drop for CoreOperationGuard {
    fn drop(&mut self) {
        CORE_OPERATION_ACTIVE.store(false, Ordering::Release);
    }
}

struct AppState {
    running_winws_args: Arc<Mutex<Option<RunningWinwsArgs>>>,
    warp_status_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    warp_toggle_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    warp_tray_busy: AtomicBool,
    warp_tray_connected: AtomicBool,
    active_strategy: Mutex<Option<String>>,
    zapret_status: Mutex<Option<(std::time::Instant, ZapretStatus)>>,
    test_process_pid: Mutex<Option<u32>>,
    status_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    strategy_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    toggle_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    quit_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    show_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    updates_item: Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>,
    update_open_requested: AtomicBool,
    strategies_submenu: Mutex<Option<tauri::menu::Submenu<tauri::Wry>>>,
    tray_handle: Mutex<Option<tauri::tray::TrayIcon<tauri::Wry>>>,
    notification_shown: AtomicBool,
    last_strategy: Mutex<Option<String>>,
    translations: Mutex<Option<TrayTranslations>>,
    temp_process_child: Mutex<Option<std::process::Child>>,
    traffic_monitor: Arc<TrafficMonitor>,
}

struct RunningWinwsArgs {
    strategy: Option<String>,
    args: Option<String>,
    checked: std::time::Instant,
    refreshing: bool,
}

#[derive(serde::Deserialize, serde::Serialize, Clone)]
struct TrayTranslations {
    warp_on: String,
    warp_off: String,
    warp_missing: String,
    warp_error: String,
    warp_loading: String,
    exit: String,
    show: String,
    updates: String,
    status_prefix: String,
    strategy_prefix: String,
    toggle_on: String,
    toggle_off: String,
    change_strategy: String,
    minimized_title: String,
    minimized_body: String,
    #[serde(default)]
    admin_required_title: String,
    #[serde(default)]
    admin_required_body: String,
    status_on: String,
    status_off: String,
}

#[derive(Clone, serde::Serialize)]
struct ZapretStatus {
    running: bool,
    strategy: Option<String>,
    mode: Option<String>,
}

fn restart_context(
    status: ZapretStatus,
    operation: &str,
) -> Result<Option<(String, String)>, String> {
    if !status.running {
        return Ok(None);
    }
    Ok(Some((
        status.strategy.ok_or_else(|| {
            format!("Cannot {operation} while zapret is running: active strategy is unknown")
        })?,
        status.mode.ok_or_else(|| {
            format!("Cannot {operation} while zapret is running: launch mode is unknown")
        })?,
    )))
}

fn manual_restart_target(status: ZapretStatus) -> Result<(String, String), String> {
    let (strategy, mode) = restart_context(status, "restart Zapret")?
        .ok_or_else(|| "Zapret is not running".to_string())?;
    if !matches!(mode.as_str(), "service" | "temporary") {
        return Err(format!("Unknown Zapret launch mode: {mode}"));
    }
    Ok((strategy, mode))
}

fn strategy_after_engine_change(
    provider: &dyn core::CoreProvider,
    previous_strategy: &str,
) -> Result<String, String> {
    let strategies = provider.strategies()?;
    strategies
        .iter()
        .find(|strategy| strategy.eq_ignore_ascii_case(previous_strategy))
        .or_else(|| {
            strategies
                .iter()
                .find(|strategy| strategy.eq_ignore_ascii_case("general"))
        })
        .or_else(|| strategies.first())
        .cloned()
        .ok_or_else(|| "No compatible strategy in the selected core".into())
}

#[derive(serde::Serialize)]
struct FiltersStatus {
    /// "disabled" | "all" | "tcp" | "udp"
    game_filter: String,
    game_tcp_range: String,
    game_udp_range: String,
    /// "none" | "any" | "loaded"
    ipset: String,
    youtube_ws: Option<core::YouTubeWsStatus>,
}

#[derive(serde::Serialize)]
struct SystemStatusReport {
    running: bool,
    strategy: Option<String>,
    zapret_service: &'static str,
    windivert_service: &'static str,
    bypass_process: &'static str,
    bypass_executable: Option<String>,
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

/// Allowed filenames that commands may read/write in the `lists/` directory.
/// Kept in sync with the three files the frontend actually uses.
const ALLOWED_LIST_FILENAMES: &[&str] = &[
    "list-general-user.txt",
    "list-exclude-user.txt",
    "ipset-exclude-user.txt",
];

/// Strategy names come from the frontend and are concatenated into shell
/// commands and filesystem paths. Upstream presets use names like
/// `general (FAKE TLS AUTO ALT2)`, so the allowed charset has to include
/// spaces and parentheses. We still reject path separators, traversal
/// sequences, and shell metacharacters that would be unsafe when the name is
/// substituted into the registry-write / service-creation bat template.
fn is_safe_strategy_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    if name.contains("..") || name.contains('/') || name.contains('\\') || name.contains(':') {
        return false;
    }
    if name.starts_with('.')
        || name.starts_with('-')
        || name.starts_with(' ')
        || name.ends_with(' ')
    {
        return false;
    }
    name.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, ' ' | '(' | ')' | '[' | ']' | '.' | '_' | '-' | '+' | ',')
    })
}

fn ensure_safe_list_filename(filename: &str) -> Result<(), String> {
    if ALLOWED_LIST_FILENAMES.contains(&filename) {
        Ok(())
    } else {
        Err(format!("Invalid list filename: {}", filename))
    }
}

/// Returns the absolute path to a tool shipped directly in the Windows
/// `System32` directory, falling back to the bare name outside Windows (so
/// unit tests and non-Windows targets still compile / run meaningfully).
///
/// Using absolute paths here avoids `PATH`-based hijacking: a malicious
/// executable placed earlier in `PATH` than System32 could otherwise be picked
/// up when we invoke `sc`, `net`, `taskkill`, `reg`, or `curl`.
///
/// NOTE: this helper is only correct for tools that live directly inside
/// `System32`. `powershell.exe`, for example, is shipped under
/// `System32\WindowsPowerShell\v1.0\powershell.exe`; use `powershell_path()`
/// instead.
fn system32_tool(name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let system_root =
            std::env::var("SystemRoot").unwrap_or_else(|_| String::from(r"C:\Windows"));
        PathBuf::from(system_root).join("System32").join(name)
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(name)
    }
}

/// Returns the absolute path to the built-in Windows PowerShell 5.x host.
/// On Windows this is always
/// `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`.
fn powershell_path() -> PathBuf {
    #[cfg(windows)]
    {
        let system_root =
            std::env::var("SystemRoot").unwrap_or_else(|_| String::from(r"C:\Windows"));
        PathBuf::from(system_root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("powershell")
    }
}

/// Lightweight shape check for a single entry in a user list. The frontend
/// already validates the same invariants, but the backend must not trust that
/// — we're about to write this string into a file that is read back by the
/// native `winws.exe` driver. Reject anything that would smuggle newlines,
/// comment markers, or shell metacharacters.
fn is_safe_list_entry(entry: &str) -> bool {
    if entry.is_empty() || entry.len() > 253 {
        return false;
    }
    // No control characters, CR/LF, tabs, or NUL.
    if entry.chars().any(|c| c.is_control()) {
        return false;
    }
    // No leading '#': the file format uses '#' to denote comments and zapret
    // must not interpret user entries as comments or be tricked into skipping
    // adjacent lines.
    if entry.starts_with('#') {
        return false;
    }
    // Conservative charset: hostnames, IPv4, IPv4/CIDR, IPv6 literal/CIDR.
    entry
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '/'))
}

/// Ensures that the requested list file resolves to a path strictly below
/// `<binaries>/lists/`. Protects against symlink-based traversal that would
/// otherwise allow the filename allowlist to be sidestepped at runtime.
fn resolve_list_path(filename: &str) -> Result<PathBuf, String> {
    ensure_safe_list_filename(filename)?;
    resolve_core_list_path(filename)
}

fn resolve_core_list_path(filename: &str) -> Result<PathBuf, String> {
    let lists_dir = find_binaries_dir().join("lists");
    let file_path = lists_dir.join(filename);

    // If the parent resolves, require the file to resolve inside it. When the
    // file does not yet exist on disk (first write), canonicalize the parent
    // and re-join the bare filename — this still blocks `..` from being smuggled
    // via a symlink at `lists/`.
    let canonical_parent = std::fs::canonicalize(&lists_dir).map_err(|e| {
        format!(
            "Failed to resolve lists directory {}: {}",
            lists_dir.display(),
            e
        )
    })?;
    let canonical_parent = strip_verbatim_prefix(canonical_parent);

    if file_path.exists() {
        let canonical_file = std::fs::canonicalize(&file_path)
            .map_err(|e| format!("Failed to resolve {}: {}", file_path.display(), e))?;
        let canonical_file = strip_verbatim_prefix(canonical_file);
        if !canonical_file.starts_with(&canonical_parent) {
            return Err(format!("List file {} escapes its directory", filename));
        }
        Ok(canonical_file)
    } else {
        Ok(canonical_parent.join(filename))
    }
}

/// Escapes a value for embedding inside a PowerShell single-quoted string.
fn ps_single_quote_escape(s: &str) -> String {
    s.replace('\'', "''")
}

/// Encodes a PowerShell script for `powershell.exe -EncodedCommand`. The
/// expected format is base64 over the UTF-16LE bytes of the script.
///
/// Passing the script via the command-line this way (as opposed to writing a
/// `.bat` into `%TEMP%` and then executing it with `-Verb RunAs`) eliminates a
/// TOCTOU window: other processes under the same user cannot swap in a
/// malicious payload between our write and the elevated execute.
fn encode_powershell_command(script: &str) -> String {
    use base64::Engine;
    let utf16_le: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    base64::engine::general_purpose::STANDARD.encode(utf16_le)
}

/// Extracts `zip_path` into `dest`, rejecting any entry whose resolved path
/// would escape `dest` (zip-slip). `dest` must already exist.
fn extract_zip_safely(zip_path: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    use std::io::Read;

    let file = std::fs::File::open(zip_path)
        .map_err(|e| format!("Failed to open {}: {}", zip_path.display(), e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| format!("Failed to read zip {}: {}", zip_path.display(), e))?;

    let canonical_dest = std::fs::canonicalize(dest)
        .map(strip_verbatim_prefix)
        .map_err(|e| format!("Failed to canonicalize {}: {}", dest.display(), e))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read zip entry {}: {}", i, e))?;

        // `enclosed_name` strips `..` and absolute-path components; if the
        // archive still contains something unsafe we bail out entirely.
        let rel = entry
            .enclosed_name()
            .ok_or_else(|| format!("Unsafe path in archive: {:?}", entry.name()))?;
        let out_path = canonical_dest.join(&rel);

        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)
                .map_err(|e| format!("Failed to create dir {}: {}", out_path.display(), e))?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create dir {}: {}", parent.display(), e))?;
        }

        // Defense in depth: even after `enclosed_name` validation, verify the
        // final write target is strictly below `dest`.
        if !out_path.starts_with(&canonical_dest) {
            return Err(format!(
                "Zip entry {} resolves outside destination",
                rel.display()
            ));
        }

        let mut out = std::fs::File::create(&out_path)
            .map_err(|e| format!("Failed to create {}: {}", out_path.display(), e))?;
        let mut buf = [0u8; 16 * 1024];
        loop {
            let n = entry
                .read(&mut buf)
                .map_err(|e| format!("Failed to read {}: {}", rel.display(), e))?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut out, &buf[..n])
                .map_err(|e| format!("Failed to write {}: {}", out_path.display(), e))?;
        }
    }
    Ok(())
}

/// Computes the SHA-256 digest of a file as a lowercase hex string.
fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Failed to open {}: {}", path.display(), e))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_encode(&hasher.finalize()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Fetches the expected SHA-256 digest of the given release asset from the
/// GitHub Releases API. Returns a lowercase hex string on success.
/// On Windows, `std::fs::canonicalize` returns the verbatim/extended-length
/// form (e.g. `\\?\C:\foo\bar`). That form is fine for Rust's file APIs but
/// breaks `cmd.exe` and downstream `.bat` scripts, which refuse to use it as
/// current directory. Strip the `\\?\` prefix for normal drive paths and
/// leave UNC/network paths alone.
fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let s = match path.to_str() {
            Some(s) => s,
            None => return path,
        };
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            // Drive-letter form: "C:\..." — safe to strip.
            let bytes = rest.as_bytes();
            if bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && bytes[2] == b'\\'
            {
                return PathBuf::from(rest);
            }
            // Verbatim UNC "\\?\UNC\server\share" — rewrite to "\\server\share".
            if let Some(unc_rest) = rest.strip_prefix("UNC\\") {
                let mut out = String::from(r"\\");
                out.push_str(unc_rest);
                return PathBuf::from(out);
            }
        }
    }
    path
}

/// Returns `path` with symlinks resolved if it exists; otherwise returns
/// `path` unchanged. We canonicalize every resolved `binaries/` root so that
/// callers composing paths via `dir.join(...)` can't be fooled by a symlink
/// swap after the initial existence check.
fn canonicalize_or_passthrough(path: PathBuf) -> PathBuf {
    match std::fs::canonicalize(&path) {
        Ok(p) => strip_verbatim_prefix(p),
        Err(_) => path,
    }
}

fn find_binaries_dir() -> PathBuf {
    // 1. Direct sibling of the exe (production after first download)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let candidate = parent.join("binaries");
            if candidate.exists() {
                return canonicalize_or_passthrough(candidate);
            }
        }
    }

    // 2. Climb up from exe (dev mode: exe is deep inside src-tauri/target/debug)
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            if let Some(d) = &dir {
                let candidate = d.join("binaries");
                if candidate.exists() {
                    return canonicalize_or_passthrough(candidate);
                }
                dir = d.parent().map(|p| p.to_path_buf());
            } else {
                break;
            }
        }
    }

    // 3. CWD fallback (tauri dev)
    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd.join("binaries");
        if candidate.exists() {
            return canonicalize_or_passthrough(candidate);
        }
    }

    // 4. Default: next to exe (will be created on first download). Don't
    // canonicalize — the directory doesn't exist yet and canonicalize() would
    // fail on Windows in that case.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join("binaries");
        }
    }

    PathBuf::from("binaries")
}

fn core_manager_at(root: impl Into<PathBuf>) -> CoreManager {
    CoreManager::new(root)
}

fn core_manager() -> CoreManager {
    core_manager_at(find_binaries_dir())
}

fn is_admin() -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    // Check this process's actual elevation, independently of Windows services
    // and of the account's membership in the Administrators group under UAC.
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }

        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut returned_length = 0;
        let success = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned_length,
        );
        CloseHandle(token);

        success != 0 && elevation.TokenIsElevated != 0
    }
}

#[cfg(all(test, windows))]
mod admin_tests {
    #[test]
    fn elevation_matches_enabled_administrator_membership() {
        use windows_sys::Win32::Security::{
            CheckTokenMembership, CreateWellKnownSid, WinBuiltinAdministratorsSid,
            SECURITY_MAX_SID_SIZE,
        };

        // Check enabled group membership independently of TokenElevation. This
        // works for both elevated and UAC-filtered test runners without services.
        unsafe {
            let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
            let mut sid_size = std::mem::size_of_val(&sid) as u32;
            assert_ne!(
                CreateWellKnownSid(
                    WinBuiltinAdministratorsSid,
                    std::ptr::null_mut(),
                    sid.as_mut_ptr().cast(),
                    &mut sid_size,
                ),
                0
            );
            let mut is_member = 0;
            assert_ne!(
                CheckTokenMembership(
                    std::ptr::null_mut(),
                    sid.as_mut_ptr().cast(),
                    &mut is_member
                ),
                0
            );
            assert_eq!(super::is_admin(), is_member != 0);
        }
    }
}

fn replace_path_case_insensitive(value: &str, old_path: &str, new_path: &str) -> Option<String> {
    if old_path.is_empty() {
        return None;
    }
    let mut result = value.to_string();
    let needle = old_path.to_ascii_lowercase();
    let mut offset = 0;
    let mut replaced = false;
    loop {
        let lowercase = result.to_ascii_lowercase();
        let Some(relative) = lowercase[offset..].find(&needle) else {
            break;
        };
        let start = offset + relative;
        let end = start + old_path.len();
        result.replace_range(start..end, new_path);
        offset = start + new_path.len();
        replaced = true;
    }
    replaced.then_some(result)
}

#[cfg(windows)]
fn zapret_service_image_path() -> Option<String> {
    let output = Command::new(system32_tool("reg.exe"))
        .args([
            "query",
            "HKLM\\SYSTEM\\CurrentControlSet\\Services\\zapret",
            "/v",
            "ImagePath",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout.lines().find_map(|line| {
        ["REG_EXPAND_SZ", "REG_SZ"].iter().find_map(|kind| {
            line.find(kind)
                .map(|position| line[position + kind.len()..].trim().to_string())
                .filter(|value| !value.is_empty())
        })
    })
}

#[cfg(windows)]
fn migrate_renamed_install_service_path() -> Result<(), String> {
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let current_root = executable
        .parent()
        .ok_or_else(|| "Application executable has no parent directory".to_string())?;
    let is_legacy_root = current_root
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("ZAPRET"));
    if !is_legacy_root {
        return Ok(());
    }
    let renamed_root = current_root
        .parent()
        .ok_or_else(|| "Application directory has no parent".to_string())?
        .join("ZAPRET UI");
    let Some(image_path) = zapret_service_image_path() else {
        return Ok(());
    };
    let Some(updated_path) = replace_path_case_insensitive(
        &image_path,
        &renamed_root.to_string_lossy(),
        &current_root.to_string_lossy(),
    ) else {
        return Ok(());
    };

    use windows_services::ServiceState;
    let was_running = matches!(
        windows_services::query_state("zapret").map_err(|error| error.to_string())?,
        Some(ServiceState::Running | ServiceState::Starting)
    );
    let status = Command::new(system32_tool("sc.exe"))
        .args(["config", "zapret", "binPath=", &updated_path])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|error| format!("Failed to update zapret service path: {error}"))?;
    if !status.success() {
        return Err("Failed to update zapret service path".to_string());
    }
    if was_running {
        let stop_status = Command::new(system32_tool("sc.exe"))
            .args(["stop", "zapret"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|error| format!("Failed to stop migrated zapret service: {error}"))?;
        if !stop_status.success()
            && windows_services::query_state("zapret").map_err(|error| error.to_string())?
                != Some(ServiceState::Stopped)
        {
            return Err("Failed to stop migrated zapret service".to_string());
        }
        windows_services::wait_for_stopped("zapret", std::time::Duration::from_secs(5)).map_err(
            |error| format!("Failed to wait for migrated zapret service to stop: {error}"),
        )?;
        let status = Command::new(system32_tool("sc.exe"))
            .args(["start", "zapret"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .map_err(|error| format!("Failed to restart migrated zapret service: {error}"))?;
        if !status.success() {
            return Err("Failed to restart migrated zapret service".to_string());
        }
    }
    Ok(())
}

fn get_local_version() -> String {
    core_manager().provider().local_version()
}

#[tauri::command]
fn get_update_proxy() -> Option<String> {
    option_env!("ZAPRET_UPDATE_PROXY").map(|s| s.to_string())
}

#[tauri::command]
fn get_local_version_cmd() -> String {
    get_local_version()
}

fn core_update_client(
    use_proxy: Option<bool>,
    custom_proxy: Option<String>,
) -> Result<reqwest::Client, String> {
    let mut client_builder = reqwest::Client::builder();

    let use_proxy = use_proxy.unwrap_or(false);
    if use_proxy {
        let proxy_url =
            custom_proxy.or_else(|| option_env!("ZAPRET_UPDATE_PROXY").map(|s| s.to_string()));
        if let Some(proxy_url) = proxy_url {
            if let Ok(proxy) = reqwest::Proxy::all(&proxy_url) {
                client_builder = client_builder.proxy(proxy);
            }
        }
    }

    client_builder.build().map_err(|e| e.to_string())
}

async fn get_remote_core_release(
    use_proxy: Option<bool>,
    custom_proxy: Option<String>,
) -> Result<core::CoreRelease, String> {
    let client = core_update_client(use_proxy, custom_proxy)?;
    resolve_stable(
        &client,
        core_manager().provider().provider_name(),
        GITHUB_USER_AGENT,
    )
    .await
}

#[tauri::command]
async fn get_remote_core_version(
    use_proxy: Option<bool>,
    custom_proxy: Option<String>,
) -> Result<String, String> {
    get_remote_core_release(use_proxy, custom_proxy)
        .await
        .map(|release| release.version)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CoreUpdateInfo {
    provider: String,
    channel: String,
    current_version: Option<String>,
    stable_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_ui_version: Option<String>,
    status: CoreUpdateStatus,
    update_available: bool,
}

#[tauri::command]
async fn get_core_update_info(
    app: tauri::AppHandle,
    use_proxy: Option<bool>,
    custom_proxy: Option<String>,
) -> Result<CoreUpdateInfo, String> {
    let release = get_remote_core_release(use_proxy, custom_proxy).await?;
    let manager = core_manager();
    let provider = manager.provider();
    let current = provider.is_installed().then(|| provider.local_version());
    let status = release.update_status(current.as_deref(), &app.package_info().version);
    Ok(CoreUpdateInfo {
        provider: release.provider,
        channel: release.channel,
        current_version: current,
        stable_version: release.version,
        min_ui_version: release.min_ui_version.map(|version| version.to_string()),
        status,
        update_available: matches!(
            status,
            CoreUpdateStatus::NotInstalled | CoreUpdateStatus::UpdateAvailable
        ),
    })
}

fn get_ui_version() -> String {
    // APP_VERSION is dynamically set by build.rs from tauri.conf.json
    env!("APP_VERSION").to_string()
}

#[tauri::command]
fn get_ui_version_cmd() -> String {
    get_ui_version()
}

#[tauri::command]
fn ensure_binaries_present() -> bool {
    let dir = find_binaries_dir();
    let manager = core_manager_at(&dir);
    if !is_admin() {
        return manager.provider().is_installed();
    }
    match CoreInstallation::new(&dir)
        .and_then(|installation| installation.prepare_active(manager.provider()))
    {
        Ok(()) => manager.provider().is_installed(),
        Err(error) => {
            eprintln!("Cannot prepare installed core: {error}");
            false
        }
    }
}

fn parse_strategy_args(strategy: &str) -> Result<String, String> {
    if !is_safe_strategy_name(strategy) {
        return Err(format!("Invalid strategy name: {}", strategy));
    }
    let filters = get_filters_status();
    core_manager().provider().parse_strategy(
        strategy,
        &GameFilterSettings {
            mode: filters.game_filter,
            tcp_range: filters.game_tcp_range,
            udp_range: filters.game_udp_range,
        },
    )
}

/// Splits a command-line arguments string into separate arguments, respecting double quotes
fn split_arguments(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for c in s.chars() {
        if c == '"' {
            in_quotes = !in_quotes;
        } else if c.is_whitespace() && !in_quotes {
            if !current.is_empty() {
                args.push(current.clone());
                current.clear();
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn ensure_strategy_user_lists(root: &std::path::Path) -> Result<(), String> {
    let lists_dir = root.join("lists");
    std::fs::create_dir_all(&lists_dir)
        .map_err(|e| format!("Failed to create user lists directory: {e}"))?;
    for (name, initial_content) in [
        ("ipset-exclude-user.txt", "203.0.113.113/32\r\n"),
        ("list-general-user.txt", "domain.example.abc\r\n"),
        ("list-exclude-user.txt", "domain.example.abc\r\n"),
    ] {
        let path = lists_dir.join(name);
        if !path.exists() {
            std::fs::write(&path, initial_content)
                .map_err(|e| format!("Failed to create {name}: {e}"))?;
        }
    }
    Ok(())
}

/// Check the service state directly, without parsing localized command output.
fn is_zapret_service_running() -> bool {
    matches!(
        windows_services::query_state("zapret"),
        Ok(Some(
            windows_services::ServiceState::Running | windows_services::ServiceState::Starting
        ))
    )
}

/// Проверяет, установлена ли служба `zapret` (даже если сейчас остановлена).
fn is_zapret_service_installed() -> bool {
    matches!(windows_services::query_state("zapret"), Ok(Some(_)))
}

fn is_winws_running() -> bool {
    probe_winws().unwrap_or(false)
}

fn probe_winws() -> std::io::Result<bool> {
    windows_processes::any_process(|entry| {
        let image = entry
            .szExeFile
            .split(|&unit| unit == 0)
            .next()
            .unwrap_or_default();
        ["winws.exe", "winws2.exe"].iter().any(|name| {
            image.len() == name.len()
                && image.iter().zip(name.bytes()).all(|(&actual, expected)| {
                    u8::try_from(actual).is_ok_and(|byte| byte.eq_ignore_ascii_case(&expected))
                })
        })
    })
}

/// Читает активную стратегию из реестра Windows
/// (записывается при установке zapret как Windows-сервис).
fn get_strategy_from_registry() -> Option<String> {
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
    };
    // The service stores the validated strategy name (at most 128 characters).
    let mut value = [0u16; 256];
    let mut size = std::mem::size_of_val(&value) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows_sys::w!("SYSTEM\\CurrentControlSet\\Services\\zapret"),
            windows_sys::w!("zapret-discord-youtube"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            value.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS {
        return None;
    }
    let value = String::from_utf16_lossy(value.split(|&unit| unit == 0).next()?);
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

// ─── Commands ─────────────────────────────────────────────────────────────────

#[tauri::command]
fn check_status_full(state: State<'_, AppState>) -> Result<SystemStatusReport, String> {
    // Use the same source of truth as the main screen. Unlike the service
    // registry, it also knows about a temporary winws launch and its strategy.
    let current_status = read_zapret_status(state.inner());

    // 2. Check zapret service
    let zapret_service = windows_services::status_label("zapret");

    // 3. Check WinDivert service
    let windivert_service = windows_services::status_label("WinDivert");

    // Both engine generations can be running on existing installations.
    let bypass_process = match probe_winws() {
        Ok(true) => "running",
        Ok(false) => "stopped",
        Err(_) => "unknown",
    };

    Ok(SystemStatusReport {
        running: current_status.running,
        strategy: current_status.strategy,
        zapret_service,
        windivert_service,
        bypass_process,
        bypass_executable: core_manager()
            .provider()
            .winws_executable()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
    })
}

/// Список стратегий из единого runtime-каталога.
#[tauri::command]
fn get_strategies() -> Result<Vec<String>, String> {
    let dir = find_binaries_dir();
    let manager = core_manager_at(&dir);
    if !is_admin() {
        return manager.provider().strategies_readonly();
    }
    CoreInstallation::new(&dir)?.prepare_active(manager.provider())?;
    manager.provider().strategies()
}

#[tauri::command]
fn remember_strategy_selection(strategy: String, state: State<'_, AppState>) -> Result<(), String> {
    let available = get_strategies()?;
    if !available.iter().any(|candidate| candidate == &strategy) {
        return Err("Selected strategy is not available".into());
    }
    *state.last_strategy.lock_unpoisoned() = Some(strategy);
    Ok(())
}

#[tauri::command]
fn import_custom_strategy(file_name: String, content: String) -> Result<String, String> {
    privileges::writable(&find_binaries_dir())?;
    let _operation_guard =
        CoreOperationGuard::acquire().map_err(|_| "strategy_import_error_busy".to_string())?;
    let path = std::path::Path::new(&file_name);
    if path.file_name().and_then(|name| name.to_str()) != Some(file_name.as_str())
        || !path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("bat"))
    {
        return Err("strategy_import_error_invalid_extension".to_string());
    }
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| "strategy_import_error_invalid_name".to_string())?;
    if !is_safe_strategy_name(name) {
        return Err("strategy_import_error_invalid_name".to_string());
    }
    let manager = core_manager();
    CoreInstallation::new(manager.provider().paths().root())?.prepare_active(manager.provider())?;
    if !manager.provider().is_installed() {
        return Err("strategy_import_error_core_missing".to_string());
    }
    manager.provider().import_custom_strategy(name, &content)?;
    Ok(name.to_owned())
}

/// Compare strings using natural sort (numbers compared numerically)
fn natural_sort_compare(a: &str, b: &str) -> std::cmp::Ordering {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();

    let mut i = 0;
    let mut j = 0;

    while i < a_chars.len() && j < b_chars.len() {
        let ca = a_chars[i];
        let cb = b_chars[j];

        // If both are digits, compare the full numbers
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            // Extract full number from a
            let mut num_a = 0u32;
            let start_i = i;
            while i < a_chars.len() && a_chars[i].is_ascii_digit() {
                num_a = num_a * 10 + (a_chars[i] as u32 - '0' as u32);
                i += 1;
            }

            // Extract full number from b
            let mut num_b = 0u32;
            let start_j = j;
            while j < b_chars.len() && b_chars[j].is_ascii_digit() {
                num_b = num_b * 10 + (b_chars[j] as u32 - '0' as u32);
                j += 1;
            }

            // Compare numbers
            if num_a != num_b {
                return num_a.cmp(&num_b);
            }

            // Numbers are equal but different lengths (e.g., "01" vs "1")
            let len_a = i - start_i;
            let len_b = j - start_j;
            if len_a != len_b {
                return len_a.cmp(&len_b);
            }
        } else {
            // Compare characters case-insensitively
            let cmp = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
            if cmp != std::cmp::Ordering::Equal {
                return cmp;
            }
            i += 1;
            j += 1;
        }
    }

    // If one string is exhausted, the shorter one comes first
    a_chars.len().cmp(&b_chars.len())
}

/// Текущий статус zapret: запущен ли и какая стратегия.
#[tauri::command]
fn get_zapret_status(state: State<'_, AppState>) -> ZapretStatus {
    // Coalesce UI, tray and traffic polls. Backend actions that depend on the
    // current state can read it directly, and launch/stop invalidate this cache.
    let mut cache = state.zapret_status.lock_unpoisoned();
    if let Some((time, status)) = &*cache {
        if time.elapsed() < std::time::Duration::from_millis(750) {
            return status.clone();
        }
    }
    let status = read_zapret_status(state.inner());
    *cache = Some((std::time::Instant::now(), status.clone()));
    status
}

fn read_zapret_status(state: &AppState) -> ZapretStatus {
    let mut running = is_winws_running();
    let is_service = is_zapret_service_running();
    if is_service {
        running = true;
    }

    let mut strategy_lock = state.active_strategy.lock_unpoisoned();

    if !running {
        *strategy_lock = None;
        return ZapretStatus {
            running: false,
            strategy: None,
            mode: None,
        };
    }

    let mode = if is_service {
        Some("service".to_string())
    } else {
        Some("temporary".to_string())
    };

    if strategy_lock.is_some() {
        return ZapretStatus {
            running: true,
            strategy: strategy_lock.clone(),
            mode,
        };
    }

    // Пробуем определить из реестра (если запущен как Windows-сервис)
    let from_reg = get_strategy_from_registry();
    if from_reg.is_some() {
        *strategy_lock = from_reg.clone();
    }

    ZapretStatus {
        running: true,
        strategy: from_reg,
        mode,
    }
}

fn refresh_traffic_filter(state: State<'_, AppState>) {
    let status = get_zapret_status(state.clone());
    if !status.running {
        *state.running_winws_args.lock_unpoisoned() = None;
        state.traffic_monitor.clear_filter();
        return;
    }
    let mut source = state.running_winws_args.lock_unpoisoned();
    if source.as_ref().is_none_or(|cached| {
        cached.strategy != status.strategy
            || (!cached.refreshing && cached.checked.elapsed() > std::time::Duration::from_secs(5))
    }) {
        let checked = std::time::Instant::now();
        let prior = source
            .as_ref()
            .filter(|cached| cached.strategy == status.strategy)
            .and_then(|cached| cached.args.clone());
        *source = Some(RunningWinwsArgs {
            strategy: status.strategy.clone(),
            args: prior,
            checked,
            refreshing: true,
        });
        let target = Arc::clone(&state.running_winws_args);
        let strategy = status.strategy.clone();
        std::thread::spawn(move || {
            let args = read_running_winws_args();
            let mut target = target.lock_unpoisoned();
            if let Some(cached) = target
                .as_mut()
                .filter(|cached| cached.checked == checked && cached.strategy == strategy)
            {
                cached.args = args;
                cached.refreshing = false;
            }
        });
    }
    if let Some(args) = source.as_ref().and_then(|source| source.args.as_deref()) {
        state.traffic_monitor.refresh_filter(
            args,
            Some(status.strategy.unwrap_or_else(|| "winws".into())),
        );
    } else {
        state.traffic_monitor.unknown_filter(status.strategy);
    }
}

fn read_running_winws_args() -> Option<String> {
    let path = core_manager()
        .provider()
        .winws_executable()
        .canonicalize()
        .ok()
        .map(strip_verbatim_prefix)?;
    let output = Command::new(powershell_path())
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", "[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); $name = [IO.Path]::GetFileName($env:ZAPRET_WINWS_PATH); $items = @(Get-CimInstance Win32_Process -OperationTimeoutSec 2 -Filter \"Name = '$name'\" | Where-Object { $_.ExecutablePath -and [IO.Path]::GetFullPath($_.ExecutablePath) -ieq $env:ZAPRET_WINWS_PATH }); if ($items.Count -eq 1 -and $items[0].CommandLine) { [Console]::Out.Write($items[0].CommandLine) }"])
        .env("ZAPRET_WINWS_PATH",path)
        .creation_flags(CREATE_NO_WINDOW).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let command_line = String::from_utf8(output.stdout).ok()?;
    running_winws_argument_suffix(&command_line).map(str::to_owned)
}

fn running_winws_argument_suffix(command_line: &str) -> Option<&str> {
    let command_line = command_line.trim();
    let args = if let Some(quoted) = command_line.strip_prefix('"') {
        quoted.split_once('"')?.1
    } else {
        command_line.split_once(char::is_whitespace)?.1
    }
    .trim();
    (!args.is_empty()).then_some(args)
}

#[cfg(test)]
mod traffic_source_tests {
    use super::*;
    #[test]
    fn reads_quoted_and_unquoted_process_arguments_without_using_edited_settings() {
        assert_eq!(
            running_winws_argument_suffix(
                r#""C:\Program Files\Zapret UI\bin\winws.exe" --wf-tcp=443 --filter-tcp=443"#
            ),
            Some("--wf-tcp=443 --filter-tcp=443")
        );
        assert_eq!(
            running_winws_argument_suffix(r#"C:\Zapret\winws.exe --wf-udp=443"#),
            Some("--wf-udp=443")
        );
        assert_eq!(
            running_winws_argument_suffix(r#""C:\Zapret\winws.exe""#),
            None
        );
        assert_eq!(running_winws_argument_suffix(""), None);
    }
}

fn refresh_traffic_routes(app: &tauri::AppHandle, state: &AppState) {
    let mut routes = providers::warp::applications::traffic_routes();
    routes.extend(providers::warp::sites::traffic_routes());
    let telegram = app.state::<telegram::TelegramState>();
    let (pid, listener) = telegram::traffic_identity(&telegram);
    state.traffic_monitor.refresh_routes(routes, pid, listener);
}

#[tauri::command]
fn start_traffic_monitor(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<TrafficSnapshot, String> {
    privileges::require("traffic")?;
    refresh_traffic_routes(&app, &state);
    refresh_traffic_filter(state.clone());
    let dll_path = find_binaries_dir().join("bin").join("WinDivert.dll");
    state.traffic_monitor.start(&dll_path)?;
    Ok(state.traffic_monitor.snapshot())
}

#[tauri::command]
fn stop_traffic_monitor(state: State<'_, AppState>) -> TrafficSnapshot {
    let dll_path = find_binaries_dir().join("bin").join("WinDivert.dll");
    state.traffic_monitor.stop(&dll_path);
    state.traffic_monitor.snapshot()
}

#[tauri::command]
fn get_traffic_snapshot(app: tauri::AppHandle, state: State<'_, AppState>) -> TrafficSnapshot {
    refresh_traffic_routes(&app, &state);
    refresh_traffic_filter(state.clone());
    state.traffic_monitor.snapshot()
}

const DEFAULT_GAME_FILTER_RANGE: &str = "1024-65535";

fn valid_game_filter_range(value: &str) -> bool {
    !value.is_empty()
        && value.split(',').all(|part| {
            let (start, end) = part.split_once('-').unwrap_or((part, part));
            if start.is_empty() || end.is_empty() || end.contains('-') {
                return false;
            }
            let Ok(start) = start.parse::<u16>() else {
                return false;
            };
            let Ok(end) = end.parse::<u16>() else {
                return false;
            };
            start > 0 && end > 0 && start <= end
        })
}

fn game_filter_settings(path: &std::path::Path) -> GameFilterSettings {
    let defaults = || GameFilterSettings {
        mode: "disabled".into(),
        tcp_range: DEFAULT_GAME_FILTER_RANGE.into(),
        udp_range: DEFAULT_GAME_FILTER_RANGE.into(),
    };
    let Ok(content) = std::fs::read_to_string(path) else {
        return defaults();
    };
    let content = content.trim_start_matches('\u{FEFF}').trim();
    if content.is_empty() {
        return defaults();
    }

    // Flowseal <= 1.10.2 used one bare mode. Keep it readable forever.
    if !content.contains('=') {
        return GameFilterSettings {
            mode: match content.to_ascii_lowercase().as_str() {
                "all" | "tcp" | "udp" => content.to_ascii_lowercase(),
                _ => "disabled".into(),
            },
            tcp_range: DEFAULT_GAME_FILTER_RANGE.into(),
            udp_range: DEFAULT_GAME_FILTER_RANGE.into(),
        };
    }

    let mut mode = None;
    let mut tcp_range = None;
    let mut udp_range = None;
    for line in content.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "mode" => mode = Some(value.trim().to_ascii_lowercase()),
            "tcp" => tcp_range = Some(value.trim().to_string()),
            "udp" => udp_range = Some(value.trim().to_string()),
            _ => {}
        }
    }
    let mode = mode
        .filter(|value| matches!(value.as_str(), "all" | "tcp" | "udp"))
        .unwrap_or_else(|| "disabled".into());
    let tcp_range = tcp_range
        .filter(|value| valid_game_filter_range(value))
        .unwrap_or_else(|| DEFAULT_GAME_FILTER_RANGE.into());
    let udp_range = udp_range
        .filter(|value| valid_game_filter_range(value))
        .unwrap_or_else(|| DEFAULT_GAME_FILTER_RANGE.into());
    GameFilterSettings {
        mode,
        tcp_range,
        udp_range,
    }
}

fn save_game_filter_settings(settings: &GameFilterSettings) -> Result<(), String> {
    let game_flag = find_binaries_dir()
        .join("utils")
        .join("game_filter.enabled");
    privileges::writable(&game_flag)?;
    // Flowseal 1.10.3 intentionally retains ranges even when disabled, so a
    // later re-enable does not silently broaden a user's selected ports.
    std::fs::write(
        game_flag,
        format!(
            "mode={}\r\ntcp={}\r\nudp={}\r\n",
            settings.mode, settings.tcp_range, settings.udp_range
        ),
    )
    .map_err(|e| e.to_string())
}

/// Состояние Game Filter и IPSet Filter по файлам конфигурации.
static IPSET_STATUS: status_files::Cache<&'static str> = Mutex::new(None);

fn ipset_mode(content: &str) -> &'static str {
    let mut lines = content
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .peekable();
    if lines.peek().is_none() {
        "any"
    } else if lines.any(|line| line == "203.0.113.113/32") {
        "none"
    } else {
        "loaded"
    }
}

#[tauri::command]
fn get_filters_status() -> FiltersStatus {
    let dir = find_binaries_dir();
    let game_settings = game_filter_settings(&dir.join("utils").join("game_filter.enabled"));

    // ── IPSet Filter: binaries/lists/ipset-all.txt ──
    let ipset_file = dir.join("lists").join("ipset-all.txt");
    let ipset = status_files::read(
        &IPSET_STATUS,
        || Ok(status_files::FileStamp::optional(&ipset_file)?.into_iter().collect()),
        |files| match files.first() {
            Some(file) => std::fs::read_to_string(&file.path).map(|text| ipset_mode(&text)),
            None => Ok("any"),
        },
    )
    .unwrap_or("any")
    .to_string();

    FiltersStatus {
        game_filter: game_settings.mode,
        game_tcp_range: game_settings.tcp_range,
        game_udp_range: game_settings.udp_range,
        ipset,
        youtube_ws: core_manager_at(&dir).provider().youtube_ws_status(),
    }
}

#[tauri::command]
fn set_youtube_ws(mode: String) -> Result<(), String> {
    let _operation = CoreOperationGuard::acquire()?;
    core_manager().provider().set_youtube_ws_mode(&mode)
}

#[tauri::command]
fn set_game_filter(
    mode: String,
    tcp_range: Option<String>,
    udp_range: Option<String>,
) -> Result<(), String> {
    if !matches!(mode.as_str(), "disabled" | "all" | "tcp" | "udp") {
        return Err("invalid_game_filter_mode".into());
    }
    let existing = game_filter_settings(
        &find_binaries_dir()
            .join("utils")
            .join("game_filter.enabled"),
    );
    let tcp_range = tcp_range.unwrap_or(existing.tcp_range);
    let udp_range = udp_range.unwrap_or(existing.udp_range);
    if !valid_game_filter_range(&tcp_range) || !valid_game_filter_range(&udp_range) {
        return Err("invalid_game_filter_range".into());
    }
    save_game_filter_settings(&GameFilterSettings {
        mode,
        tcp_range,
        udp_range,
    })
}

#[tauri::command]
fn set_ipset_filter(mode: String) -> Result<(), String> {
    let dir = find_binaries_dir();
    privileges::writable(&dir.join("lists"))?;
    let ipset_file = dir.join("lists").join("ipset-all.txt");
    let backup_file = dir.join("lists").join("ipset-all.txt.backup");

    match mode.as_str() {
        "none" => {
            // Записываем dummy IP для состояния none
            std::fs::write(&ipset_file, "203.0.113.113/32\n").map_err(|e| e.to_string())?;
        }
        "any" => {
            // Перед тем как сделать пустой файл, сохраняем бэкап если есть реальные данные
            // (не пустой и не содержащий dummy IP)
            if ipset_file.exists() && !backup_file.exists() {
                let content = std::fs::read_to_string(&ipset_file).unwrap_or_default();
                let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
                if !lines.is_empty() && !lines.iter().any(|l| l.trim() == "203.0.113.113/32") {
                    std::fs::copy(&ipset_file, &backup_file).map_err(|e| e.to_string())?;
                }
            }
            // Создаем пустой файл
            std::fs::write(&ipset_file, "").map_err(|e| e.to_string())?;
        }
        "loaded" => {
            // Восстанавливаем из бэкапа если он есть и содержит реальные данные
            if backup_file.exists() {
                let backup_content = std::fs::read_to_string(&backup_file).unwrap_or_default();
                let backup_lines: Vec<&str> = backup_content
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .collect();
                // Проверяем что бэкап не содержит dummy IP
                if !backup_lines.is_empty()
                    && !backup_lines.iter().any(|l| l.trim() == "203.0.113.113/32")
                {
                    std::fs::copy(&backup_file, &ipset_file).map_err(|e| e.to_string())?;
                } else {
                    // Бэкап поврежден (содержит none), создаем дефолтный
                    let default_ips = "185.65.148.0/22\n192.229.128.0/17\n";
                    std::fs::write(&ipset_file, default_ips).map_err(|e| e.to_string())?;
                }
            } else {
                // Если бэкапа нет, создаем дефолтный список
                let default_ips = "185.65.148.0/22\n192.229.128.0/17\n";
                std::fs::write(&ipset_file, default_ips).map_err(|e| e.to_string())?;
            }
        }
        _ => return Err(format!("Invalid IPSet mode: {}", mode)),
    }
    *IPSET_STATUS.lock_unpoisoned() = None;

    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct FakeFileItem {
    pub name: String,
    pub filename: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct FakesInfo {
    pub current_discord_fake: String,
    pub current_game_fake: String,
    pub available_fakes: Vec<FakeFileItem>,
}

/// Возвращает информацию о доступных фейках и текущих активных фейках
#[tauri::command]
fn get_fakes_info() -> Result<FakesInfo, String> {
    let bin_dir = find_binaries_dir().join("bin");
    if !bin_dir.exists() {
        return Err("bin folder not found".to_string());
    }

    let files = || fake_file_stamps(&bin_dir);
    status_files::read(&FAKES_STATUS, files, |files| read_fakes(files, true))
        .or_else(|_| read_fakes(&files()?, false))
        .map_err(|error| error.to_string())
}

static FAKES_STATUS: status_files::Cache<FakesInfo> = Mutex::new(None);
const ACTIVE_DISCORD_FAKE: &str = "ACTIVE_DISCORD_UDP.bin";
const ACTIVE_GAME_FAKE: &str = "ACTIVE_GAME_UDP.bin";

fn fake_file_stamps(bin_dir: &std::path::Path) -> std::io::Result<Vec<status_files::FileStamp>> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(bin_dir)?.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if path.extension().is_some_and(|extension| extension == "bin")
            && (!name.starts_with("ACTIVE_") || matches!(name, ACTIVE_DISCORD_FAKE | ACTIVE_GAME_FAKE))
        {
            files.extend(status_files::FileStamp::optional(&path)?);
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn read_fakes(files: &[status_files::FileStamp], strict: bool) -> std::io::Result<FakesInfo> {
    let mut discord_hash = None;
    let mut game_hash = None;
    let mut available = Vec::new();
    for file in files {
        let path = &file.path;
        let (Some(filename), Some(name)) = (
            path.file_name().and_then(|value| value.to_str()),
            path.file_stem().and_then(|value| value.to_str()),
        ) else {
            continue;
        };
        let hash = match sha256_file(path) {
            Ok(hash) => Some(hash),
            Err(error) if strict => return Err(std::io::Error::other(error)),
            Err(_) => None,
        };
        match filename {
            ACTIVE_DISCORD_FAKE => discord_hash = hash,
            ACTIVE_GAME_FAKE => game_hash = hash,
            _ => available.push((
                FakeFileItem {
                    name: name.into(),
                    filename: filename.into(),
                },
                hash,
            )),
        }
    }
    available.sort_by(|(a, _), (b, _)| natural_sort_compare(&a.name, &b.name));
    let active_name = |active: Option<String>, default: &str| {
        available
            .iter()
            .rev()
            .find(|(_, hash)| active.is_some() && *hash == active)
            .map(|(file, _)| file.name.clone())
            .unwrap_or_else(|| default.to_string())
    };
    Ok(FakesInfo {
        current_discord_fake: active_name(discord_hash, "quic_initial_steamcommunity_com"),
        current_game_fake: active_name(game_hash, "quic_initial_dbankcloud_ru"),
        available_fakes: available.into_iter().map(|(file, _)| file).collect(),
    })
}

/// Заменяет активный фейк (discord или game) на указанный файл-фейк
#[tauri::command]
fn set_active_fake(fake_type: String, fake_name: String) -> Result<(), String> {
    let bin_dir = find_binaries_dir().join("bin");
    if !bin_dir.exists() {
        return Err("bin folder not found".to_string());
    }

    let target_bin = match fake_type.as_str() {
        "discord" => ACTIVE_DISCORD_FAKE,
        "game" => ACTIVE_GAME_FAKE,
        _ => return Err("Invalid fake type".to_string()),
    };

    if fake_name.contains('/') || fake_name.contains('\\') || fake_name.contains("..") {
        return Err("Invalid fake file name".to_string());
    }

    let source_path = bin_dir.join(format!("{}.bin", fake_name));
    if !source_path.exists() {
        return Err(format!("Fake file '{}.bin' not found", fake_name));
    }

    let target_bin_path = bin_dir.join(target_bin);
    privileges::writable(&target_bin_path)?;
    privileges::writable(&bin_dir)?;

    if target_bin_path.exists() {
        let _ = std::fs::remove_file(&target_bin_path);
    }

    let result = std::fs::copy(&source_path, &target_bin_path);
    *FAKES_STATUS.lock_unpoisoned() = None;
    result.map_err(|e| format!("Failed to replace active fake: {}", e))?;

    Ok(())
}

/// Запускает стратегию по имени из runtime-каталога.
#[tauri::command]
fn start_zapret(
    _app: tauri::AppHandle,
    strategy: String,
    mode: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    privileges::require("service")?;
    if !is_safe_strategy_name(&strategy) {
        return Err(format!("Invalid strategy name: {}", strategy));
    }
    // Frontend's "one-shot" button sends `temporary`; a couple of code paths
    // still reference `temp` historically. Accept both, and anything else is
    // rejected. Only `service` takes the elevated branch below.
    let mode_is_service = mode == "service";
    let mode_is_temp = mode == "temporary" || mode == "temp";
    if !mode_is_service && !mode_is_temp {
        return Err(format!("Invalid mode: {}", mode));
    }

    let dir = find_binaries_dir();
    // Стратегии из каталога, как и прежние BAT-файлы, ожидают эти списки.
    ensure_strategy_user_lists(&dir)?;

    let launch_args = parse_strategy_args(&strategy)?;
    let executable = core_manager_at(&dir).provider().winws_executable();
    let zapret2 = executable
        .file_name()
        .is_some_and(|name| name == "winws2.exe");

    // Validate the strategy before stopping the old process. Keep its handle
    // and abort if termination fails, rather than launching a second child.
    {
        let mut child_lock = state.temp_process_child.lock_unpoisoned();
        if let Some(child) = child_lock.as_mut() {
            owned_process::stop(child)
                .map_err(|error| format!("Cannot stop the temporary Zapret process: {error}"))?;
        }
        *child_lock = None;
    }

    if mode == "service" {
        let args = if zapret2 {
            format!("--chdir {launch_args}")
        } else {
            launch_args.clone()
        };

        // Canonicalize winws.exe before writing it into the service binPath in
        // the registry. That way the service points at the *real* executable
        // under `binaries/bin/`, not at a symlink that could later be
        // redirected to an attacker-controlled binary.
        let bin_path = std::fs::canonicalize(&executable)
            .map(strip_verbatim_prefix)
            .map_err(|e| format!("Failed to resolve {}: {}", executable.display(), e))?;
        if !bin_path.starts_with(&dir) {
            return Err(format!(
                "Zapret executable resolves outside binaries dir: {}",
                bin_path.display()
            ));
        }
        let bin_str = bin_path.to_str().unwrap_or_default();

        // Проверяем что аргументы не пустые
        if args.is_empty() {
            return Err("Не удалось получить аргументы стратегии".to_string());
        }

        // Собираем PowerShell-скрипт, который:
        //   1) останавливает и удаляет старый сервис zapret (если есть),
        //   2) регистрирует новый через New-Service — тот принимает binPath
        //      как обычную .NET-строку и сам корректно передаёт её в SCM,
        //      поэтому нам не нужно вручную экранировать кавычки для
        //      sc.exe / cmd.exe,
        //   3) стартует сервис и сохраняет имя стратегии в реестре.
        //
        // Скрипт запускается через `powershell.exe -EncodedCommand <base64>`
        // под Start-Process -Verb RunAs. Это убирает промежуточный temp .bat,
        // в который раньше можно было подменить содержимое между записью и
        // elevated-исполнением (TOCTOU).
        let ps_script = format!(
            r#"{cleanup}
$exe = '{exe}'
$svcArgs = '{args}'
$strategy = '{strategy}'
$binPath = '"' + $exe + '" ' + $svcArgs
New-Service -Name zapret `
    -BinaryPathName $binPath `
    -StartupType Automatic `
    -DisplayName 'zapret' `
    -Description 'Zapret DPI bypass software' -ErrorAction Stop | Out-Null
try {{
    Start-Service -Name zapret -ErrorAction Stop
}} catch {{
    & "$env:SystemRoot\System32\sc.exe" query zapret
    exit 1
}}
& "$env:SystemRoot\System32\reg.exe" add 'HKLM\System\CurrentControlSet\Services\zapret' /v zapret-discord-youtube /t REG_SZ /d $strategy /f | Out-Null
"#,
            cleanup = STOP_ZAPRET_SERVICE_SCRIPT,
            exe = ps_single_quote_escape(bin_str),
            args = ps_single_quote_escape(&args),
            strategy = ps_single_quote_escape(&strategy),
        );

        let encoded = encode_powershell_command(&ps_script);
        let mut cmd = Command::new(powershell_path());
        cmd.args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            ELEVATED_PS_LAUNCH_COMMAND,
        ]);
        cmd.env("ZAPRET_PS_PAYLOAD", &encoded);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        match cmd.output() {
            Ok(out) => {
                if !out.status.success() {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    return Err(format!("Ошибка запуска сервиса: {}", stderr));
                }
            }
            Err(e) => {
                return Err(format!("Не удалось запустить PowerShell: {}", e));
            }
        }
    } else {
        if !executable.is_file() {
            return Err(format!(
                "Zapret executable not found: {}",
                executable.display()
            ));
        }

        let args = split_arguments(&launch_args);

        let mut cmd = Command::new(&executable);
        cmd.args(&args);
        if zapret2 {
            cmd.current_dir(dir.join("bin"));
        }
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Cannot start {}: {e}", executable.display()))?;
        if zapret2 {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return Err(format!("winws2.exe exited during startup: {status}"));
            }
        }

        *state.temp_process_child.lock_unpoisoned() = Some(child);
    }

    *state.active_strategy.lock_unpoisoned() = Some(strategy.clone());
    *state.running_winws_args.lock_unpoisoned() = Some(RunningWinwsArgs {
        strategy: Some(strategy.clone()),
        args: Some(launch_args),
        checked: std::time::Instant::now(),
        refreshing: false,
    });
    *state.last_strategy.lock_unpoisoned() = Some(strategy);
    *state.zapret_status.lock_unpoisoned() = None;
    Ok("Connected".into())
}

/// Restart the active strategy in its actual launch mode, not the UI selection.
#[tauri::command]
fn restart_zapret(app: tauri::AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    privileges::require("service")?;
    let _operation = CoreOperationGuard::acquire()?;
    if strategy_test::is_running() {
        return Err("Cannot restart Zapret while strategy testing is in progress".into());
    }
    let (strategy, mode) = manual_restart_target(read_zapret_status(&state))?;
    if mode == "temporary" {
        let mut child_lock = state.temp_process_child.lock_unpoisoned();
        let child = child_lock
            .as_mut()
            .ok_or_else(|| "The temporary Zapret process is not owned by ZAPRET UI".to_string())?;
        if child
            .try_wait()
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Err("The temporary Zapret process is no longer running".into());
        }
    }

    // start_zapret stops the registered service (or the owned child) before
    // creating the replacement and re-applies the current strategy arguments.
    // Do not call stop_zapret for a temporary restart: it also deletes services.
    let result = start_zapret(app, strategy, mode, state.clone()).map(|_| ());
    *state.zapret_status.lock_unpoisoned() = None;
    result
}

const STOP_ZAPRET_SERVICE_SCRIPT: &str = r#"$ErrorActionPreference = 'Continue'
$sys = "$env:SystemRoot\System32"
# Stop only the process registered for our service. Waiting in Stop-Service can
# hang while winws handles traffic through a concurrently running local proxy.
$query = & "$sys\sc.exe" queryex zapret 2>$null
$pidMatch = $query | Select-String -Pattern 'PID\s*:\s*(\d+)'
if ($pidMatch -and $pidMatch.Matches[0].Groups[1].Value -ne '0') {
    $servicePid = $pidMatch.Matches[0].Groups[1].Value
    & "$sys\taskkill.exe" /F /T /PID $servicePid 2>$null | Out-Null
}
if (Get-Service -Name zapret -ErrorAction SilentlyContinue) {
    & "$sys\sc.exe" stop zapret | Out-Null
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        $remaining = Get-Service -Name zapret -ErrorAction SilentlyContinue
        if (-not $remaining -or $remaining.Status -eq 'Stopped') { break }
        Start-Sleep -Milliseconds 100
    }
    $remaining = Get-Service -Name zapret -ErrorAction SilentlyContinue
    if ($remaining -and $remaining.Status -ne 'Stopped') { exit 1 }
    & "$sys\sc.exe" delete zapret | Out-Null
}
"#;

fn stop_zapret_internal() -> Result<(), String> {
    privileges::require("service")?;
    let encoded = encode_powershell_command(STOP_ZAPRET_SERVICE_SCRIPT);
    let status = Command::new(powershell_path())
        .args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            ELEVATED_PS_LAUNCH_COMMAND,
        ])
        .env("ZAPRET_PS_PAYLOAD", &encoded)
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("PowerShell process exited with status: {}", s)),
        Err(e) => Err(format!("Failed to start PowerShell: {}", e)),
    }
}

/// Полностью останавливает zapret.
/// Without administrator rights returns a recoverable error before any changes.
#[tauri::command]
fn stop_zapret(state: State<'_, AppState>) -> Result<(), String> {
    privileges::require("service")?;
    {
        let mut child_lock = state.temp_process_child.lock_unpoisoned();
        if let Some(mut child) = child_lock.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    if let Err(error) = stop_zapret_internal() {
        *state.zapret_status.lock_unpoisoned() = None;
        return Err(error);
    }
    *state.active_strategy.lock_unpoisoned() = None;
    *state.running_winws_args.lock_unpoisoned() = None;
    state.traffic_monitor.clear_filter();
    *state.zapret_status.lock_unpoisoned() = None;
    Ok(())
}

fn stop_zapret_on_exit(state: State<'_, AppState>) {
    {
        let mut child_lock = state.temp_process_child.lock_unpoisoned();
        if let Some(mut child) = child_lock.take() {
            if let Err(error) = owned_process::stop(&mut child) {
                eprintln!("Failed to stop temporary winws process: {error}");
            }
        }
    }
}

// ─── User Lists Management ────────────────────────────────────────────────────

/// Reads lines from a file in the lists directory, filtering out comments and empty lines
#[tauri::command]
fn read_user_list(filename: String) -> Result<Vec<String>, String> {
    let file_path = resolve_list_path(&filename)?;

    if !file_path.exists() {
        return Ok(Vec::new());
    }

    let content = std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Failed to read {}: {}", filename, e))?;

    let lines: Vec<String> = content
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|s| s.to_string())
        .collect();

    Ok(lines)
}

/// Writes lines to a file in the lists directory
#[tauri::command]
fn write_user_list(filename: String, lines: Vec<String>) -> Result<(), String> {
    let file_path = resolve_list_path(&filename)?;
    privileges::writable(&file_path)?;

    for line in &lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !is_safe_list_entry(trimmed) {
            return Err(format!("Invalid list entry: {}", trimmed));
        }
    }

    let content = lines.join("\r\n");
    std::fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write {}: {}", filename, e))?;

    Ok(())
}

/// Adds a line to a user list file
#[tauri::command]
fn add_to_user_list(filename: String, entry: String) -> Result<(), String> {
    let file_path = resolve_list_path(&filename)?;
    privileges::writable(&file_path)?;
    let entry_trimmed = entry.trim();
    if !is_safe_list_entry(entry_trimmed) {
        return Err(format!("Invalid list entry: {}", entry_trimmed));
    }

    let mut lines = if file_path.exists() {
        let content = std::fs::read_to_string(&file_path)
            .map_err(|e| format!("Failed to read {}: {}", filename, e))?;
        content
            .lines()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .map(|s| s.to_string())
            .collect::<Vec<String>>()
    } else {
        Vec::new()
    };

    // Check for duplicates
    if !lines.iter().any(|l| l.trim() == entry_trimmed) {
        lines.push(entry_trimmed.to_string());
        let content = lines.join("\r\n");
        std::fs::write(&file_path, content)
            .map_err(|e| format!("Failed to write {}: {}", filename, e))?;
    }

    Ok(())
}

/// Removes a line from a user list file
#[tauri::command]
fn remove_from_user_list(filename: String, entry: String) -> Result<(), String> {
    let file_path = resolve_list_path(&filename)?;
    privileges::writable(&file_path)?;

    if !file_path.exists() {
        return Ok(());
    }

    let content = std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Failed to read {}: {}", filename, e))?;

    let entry_trimmed = entry.trim();
    let lines: Vec<String> = content
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && line.trim() != entry_trimmed)
        .map(|s| s.to_string())
        .collect();

    let content = lines.join("\r\n");
    std::fs::write(&file_path, content)
        .map_err(|e| format!("Failed to write {}: {}", filename, e))?;

    Ok(())
}

/// Saves user list to a text file selected by the user via Save File Dialog
#[tauri::command]
fn save_user_list_to_file(filename: String) -> Result<bool, String> {
    let lines = read_user_list(filename.clone())?;
    let content = lines.join("\r\n");

    let default_name = if filename.contains("general") {
        "list-general-user.txt"
    } else if filename.contains("exclude") {
        "list-exclude-user.txt"
    } else {
        "user-list.txt"
    };

    let file_path = rfd::FileDialog::new()
        .set_title("Сохранить список как...")
        .add_filter("Text Files (*.txt)", &["txt"])
        .set_file_name(default_name)
        .save_file();

    if let Some(path) = file_path {
        std::fs::write(&path, content).map_err(|e| format!("Не удалось сохранить файл: {}", e))?;
        Ok(true)
    } else {
        Ok(false)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BackupData {
    version: u32,
    include: Vec<String>,
    exclude: Vec<String>,
    ips: Vec<String>,
}

impl BackupData {
    fn parse(content: &str) -> Result<Self, String> {
        let mut backup: Self = serde_json::from_str(content.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("Неверный формат файла резервной копии: {e}"))?;
        if backup.version != 1 {
            return Err(format!(
                "Неподдерживаемая версия резервной копии: {}",
                backup.version
            ));
        }
        // Validate every list before replacing any existing data.
        for lines in [&mut backup.include, &mut backup.exclude, &mut backup.ips] {
            for line in lines.iter() {
                let trimmed = line.trim();
                if !trimmed.is_empty() && !is_safe_list_entry(trimmed) {
                    return Err(format!("Invalid list entry: {trimmed}"));
                }
            }
            *lines = lines
                .iter()
                .map(|line| line.trim())
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect();
        }
        Ok(backup)
    }

    fn restore(&self, paths: &[PathBuf; 3]) -> Result<(), String> {
        for path in paths { privileges::writable(path)?; }
        // Preserve exact file contents (including comments) for recovery.
        let originals: Vec<Option<Vec<u8>>> = paths
            .iter()
            .map(|path| match std::fs::read(path) {
                Ok(content) => Ok(Some(content)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(format!("Failed to read {}: {error}", path.display())),
            })
            .collect::<Result<_, _>>()?;
        let lists = [&self.include, &self.exclude, &self.ips];
        for (index, (path, lines)) in paths.iter().zip(lists).enumerate() {
            if let Err(error) = std::fs::write(path, lines.join("\r\n")) {
                let mut message = format!("Failed to write {}: {error}", path.display());
                // Include the failed write: it may have truncated the file.
                for (path, original) in paths[..=index].iter().zip(&originals) {
                    let restored = match original {
                        Some(content) => std::fs::write(path, content),
                        None => match std::fs::remove_file(path) {
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                            result => result,
                        },
                    };
                    if let Err(error) = restored {
                        message
                            .push_str(&format!("; failed to restore {}: {error}", path.display()));
                    }
                }
                return Err(message);
            }
        }
        Ok(())
    }
}

/// Exports all lists (include, exclude, ips) to a JSON backup file
#[tauri::command]
fn export_backup_file(app: tauri::AppHandle) -> Result<bool, String> {
    let include = read_user_list("list-general-user.txt".to_string())?;
    let exclude = read_user_list("list-exclude-user.txt".to_string())?;
    let ips = read_user_list("ipset-exclude-user.txt".to_string())?;

    let backup = BackupData {
        version: 1,
        include,
        exclude,
        ips,
    };

    let mut document = serde_json::to_value(&backup).map_err(|e| e.to_string())?;
    document["appearance"] = serde_json::to_value(appearance::load_appearance_preferences(app.clone())?).map_err(|e| e.to_string())?;
    document["ui_preferences"] = serde_json::to_value(ui_preferences::load_ui_preferences(app.clone())?).map_err(|e| e.to_string())?;
    document["test_targets"] = serde_json::Value::String(strategy_test::load_custom_test_targets(app)?);
    let content = serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?;

    let file_path = rfd::FileDialog::new()
        .set_title("Сохранить резервную копию...")
        .add_filter("JSON Files (*.json)", &["json"])
        .set_file_name("zapret-backup.json")
        .save_file();

    if let Some(path) = file_path {
        std::fs::write(&path, content)
            .map_err(|e| format!("Не удалось сохранить файл резервной копии: {}", e))?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Imports all lists (include, exclude, ips) from a JSON backup file
#[tauri::command]
fn import_backup_file(app: tauri::AppHandle) -> Result<Option<serde_json::Value>, String> {
    let file_path = rfd::FileDialog::new()
        .set_title("Восстановить резервную копию...")
        .add_filter("JSON Files (*.json)", &["json"])
        .pick_file();

    if let Some(path) = file_path {
        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("Не удалось прочитать файл резервной копии: {}", e))?;

        let backup = BackupData::parse(&content)?;
        let document: serde_json::Value = serde_json::from_str(content.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
        let mut extra = Vec::<(PathBuf, Vec<u8>)>::new();
        if let Some(value) = document.get("appearance").filter(|v| !v.is_null()) {
            let prefs: appearance::AppearancePreferences = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            appearance::validate_preferences(&prefs)?;
            extra.push((ui_preferences::path(&app, "appearance.json")?, serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?));
        }
        if let Some(value) = document.get("ui_preferences").filter(|v| !v.is_null()) {
            let mut prefs = ui_preferences::load_ui_preferences(app.clone())?.unwrap_or_default();
            let imported: ui_preferences::Preferences = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
            ui_preferences::validate(&imported)?;
            prefs.extend(imported);
            extra.push((ui_preferences::path(&app, "ui-preferences.json")?, serde_json::to_vec_pretty(&prefs).map_err(|e| e.to_string())?));
        }
        if let Some(value) = document.get("test_targets").filter(|v| !v.is_null()) {
            if strategy_test::is_running() { return Err("wizard_error_already_running".into()); }
            let targets = value.as_str().ok_or("Invalid test targets")?;
            strategy_test::validate_custom_targets(targets)?;
            extra.push((strategy_test::custom_targets_path(&app)?, targets.as_bytes().to_vec()));
        }
        let paths = [resolve_list_path("list-general-user.txt")?, resolve_list_path("list-exclude-user.txt")?, resolve_list_path("ipset-exclude-user.txt")?];
        let originals = extra.iter().map(|(path, _)| match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }).collect::<Result<Vec<_>, _>>()?;
        let mut written = 0;
        let outcome = (|| {
            for (path, data) in &extra { ui_preferences::atomic_write(path, data)?; written += 1; }
            backup.restore(&paths)
        })();
        if let Err(mut error) = outcome {
            for ((path, _), original) in extra.iter().zip(originals).take(written) {
                let result = if let Some(bytes) = original { ui_preferences::atomic_write(path, &bytes) } else { std::fs::remove_file(path).map_err(|e| e.to_string()) };
                if let Err(rollback) = result { error.push_str(&format!("; rollback failed: {rollback}")); }
            }
            return Err(error);
        }
        let mut restored = serde_json::to_value(backup).map_err(|e| e.to_string())?;
        restored["extended"] = serde_json::Value::Bool(!extra.is_empty());
        Ok(Some(restored))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod backup_tests {
    use super::BackupData;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

    struct ListsDirectory(PathBuf);

    impl ListsDirectory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "zapret-backup-test-{}-{}",
                std::process::id(),
                NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn paths(&self) -> [PathBuf; 3] {
            ["include.txt", "exclude.txt", "ips.txt"].map(|name| self.0.join(name))
        }
    }

    impl Drop for ListsDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn restores_every_entry_and_returns_the_same_snapshot() {
        let directory = ListsDirectory::new();
        let paths = directory.paths();
        let original = BackupData {
            version: 1,
            include: (0..1000).map(|i| format!("site{i}.example.com")).collect(),
            exclude: vec!["exclude.example.com".into(), "other.example.com".into()],
            ips: vec![
                "192.0.2.1".into(),
                "198.51.100.0/24".into(),
                "2001:db8::/32".into(),
            ],
        };
        let backup = BackupData::parse(&serde_json::to_string(&original).unwrap()).unwrap();
        backup.restore(&paths).unwrap();
        for (path, expected) in paths
            .iter()
            .zip([&backup.include, &backup.exclude, &backup.ips])
        {
            let actual: Vec<String> = std::fs::read_to_string(path)
                .unwrap()
                .lines()
                .map(str::to_owned)
                .collect();
            assert_eq!(&actual, expected);
        }
    }

    #[test]
    fn accepts_utf8_bom_and_normalizes_empty_and_padded_entries() {
        let backup = BackupData::parse(
            "\u{feff}{\"version\":1,\"include\":[\" example.com \" ,\"\"],\"exclude\":[],\"ips\":[\" 192.0.2.1 \"]}",
        )
        .unwrap();
        assert_eq!(backup.include, ["example.com"]);
        assert!(backup.exclude.is_empty());
        assert_eq!(backup.ips, ["192.0.2.1"]);
    }

    #[test]
    fn rejects_invalid_later_lists_and_unsupported_or_incomplete_backups() {
        for content in [
            r#"{"version":1,"include":["example.com"],"exclude":["bad\nentry"],"ips":[]}"#,
            r##"{"version":1,"include":["example.com"],"exclude":[],"ips":["#comment"]}"##,
            r#"{"version":2,"include":[],"exclude":[],"ips":[]}"#,
            r#"{"version":1,"include":[],"exclude":[]}"#,
        ] {
            assert!(BackupData::parse(content).is_err());
        }
    }

    #[test]
    fn restores_original_bytes_after_a_later_write_fails() {
        let directory = ListsDirectory::new();
        let mut paths = directory.paths();
        let original = b"# Keep original comments\nold.example.com\n";
        std::fs::write(&paths[0], original).unwrap();
        // The third path cannot be created; the first two writes succeed.
        paths[2] = directory.0.join("missing-parent").join("ips.txt");
        let backup = BackupData::parse(
            r#"{"version":1,"include":["new.example.com"],"exclude":["exclude.example.com"],"ips":["192.0.2.1"]}"#,
        )
        .unwrap();
        assert!(backup
            .restore(&paths)
            .unwrap_err()
            .contains("Failed to write"));
        assert_eq!(std::fs::read(&paths[0]).unwrap(), original);
        assert!(!paths[1].exists());
    }

    #[test]
    fn empty_lists_replace_existing_contents() {
        let directory = ListsDirectory::new();
        let paths = directory.paths();
        for path in &paths {
            std::fs::write(path, "old.example.com").unwrap();
        }
        let backup =
            BackupData::parse(r#"{"version":1,"include":[],"exclude":[],"ips":[]}"#).unwrap();
        backup.restore(&paths).unwrap();
        for path in &paths {
            assert!(std::fs::read(path).unwrap().is_empty());
        }
    }
}

/// Updates the IPSet list from the provider's upstream source.
#[tauri::command]
async fn update_ipset_list() -> Result<ipset::UpdateResult, String> {
    let _operation = CoreOperationGuard::acquire()?;
    privileges::writable(&find_binaries_dir().join("lists"))?;
    update_ipset_list_inner().await
}

async fn update_ipset_list_inner() -> Result<ipset::UpdateResult, String> {
    let dir = find_binaries_dir();
    let manager = core_manager_at(&dir);
    let provider = manager.provider();
    let list_file = provider.paths().lists_dir().join("ipset-all.txt");
    let download_file = provider
        .paths()
        .lists_dir()
        .join(format!(".ipset-all-download-{}.txt", std::process::id()));
    let url = provider.ipset_url();
    let _ = std::fs::remove_file(&download_file);

    // Check if curl exists in System32
    let curl_path = std::path::Path::new(r"C:\Windows\System32\curl.exe");
    let output = if curl_path.exists() {
        Command::new(curl_path)
            .args(["-L", "-o", download_file.to_str().unwrap_or(""), url])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    } else {
        // Fallback to PowerShell
        let ps_cmd = format!(
            "$url = '{}'; $out = '{}'; try {{ $res = Invoke-WebRequest -Uri $url -TimeoutSec 30 -UseBasicParsing; if ($res.StatusCode -eq 200) {{ $res.Content | Out-File -FilePath $out -Encoding UTF8 }} else {{ exit 1 }} }} catch {{ exit 1 }}",
            url,
            download_file.to_str().unwrap_or("")
        );
        Command::new(powershell_path())
            .args(["-NoProfile", "-Command", &ps_cmd])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    };

    match output {
        Ok(out) if out.status.success() => {
            // Validate the downloaded content looks like an IP/CIDR list before
            // handing it off to winws.exe. The remote file is plain text and
            // line-based, so we reject anything that isn't a plausible IPv4/
            // IPv6 literal (with optional /prefix). If the remote is
            // compromised and starts serving something else, we delete the
            // file and fail rather than silently loading garbage.
            let content = std::fs::read_to_string(&download_file)
                .map_err(|e| format!("Failed to read downloaded file: {}", e))?;

            let mut count = 0usize;
            for (idx, raw) in content.lines().enumerate() {
                let line = raw.trim().trim_start_matches('\u{feff}');
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if !is_ip_or_cidr(line) {
                    let _ = std::fs::remove_file(&download_file);
                    return Err(format!(
                        "Downloaded ipset list is not valid (line {}): {:?}",
                        idx + 1,
                        line
                    ));
                }
                count += 1;
            }
            if count == 0 {
                let _ = std::fs::remove_file(&download_file);
                return Err("Downloaded ipset list is empty".to_string());
            }
            let lists = provider.paths().lists_dir();
            let result = providers::wiresock::setup::preserve_legacy_ipset(&lists, &lists)
                .and_then(|()| ipset::install_if_changed(&list_file, &content));
            if result.as_ref().is_ok_and(|result| result.changed) {
                *IPSET_STATUS.lock_unpoisoned() = None;
            }
            let _ = std::fs::remove_file(&download_file);
            result
        }
        Ok(out) => {
            let _ = std::fs::remove_file(&download_file);
            let stderr = String::from_utf8_lossy(&out.stderr);
            Err(format!("Failed to update IPSet list: {}", stderr))
        }
        Err(e) => {
            let _ = std::fs::remove_file(&download_file);
            Err(format!("Failed to execute update command: {}", e))
        }
    }
}

/// Validates that `s` is a syntactically plausible IPv4, IPv4/CIDR, IPv6 or
/// IPv6/CIDR literal. Intentionally loose on range checks (we care about
/// shape, not correctness): the existing file format is consumed by zapret,
/// not parsed as a network spec here.
fn is_ip_or_cidr(s: &str) -> bool {
    let (addr, prefix) = match s.split_once('/') {
        Some((a, p)) => (a, Some(p)),
        None => (s, None),
    };
    if addr.is_empty() {
        return false;
    }
    let is_ipv4 = addr.parse::<std::net::Ipv4Addr>().is_ok();
    let is_ipv6 = addr.parse::<std::net::Ipv6Addr>().is_ok();
    if !is_ipv4 && !is_ipv6 {
        return false;
    }
    match prefix {
        None => true,
        Some(p) => match p.parse::<u8>() {
            Ok(n) if is_ipv4 && n <= 32 => true,
            Ok(n) if is_ipv6 && n <= 128 => true,
            _ => false,
        },
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CoreUpdateResult {
    status: &'static str,
    restart_attempted: bool,
    restarted: bool,
    ipset_updated: bool,
    warnings: Vec<String>,
}

#[tauri::command]
async fn download_and_install_update(
    app: tauri::AppHandle,
    window: tauri::Window,
    use_proxy: Option<bool>,
    custom_proxy: Option<String>,
    state: State<'_, AppState>,
) -> Result<CoreUpdateResult, String> {
    let _operation_guard = CoreOperationGuard::acquire()?;
    let client = core_update_client(use_proxy, custom_proxy)?;
    let dir = find_binaries_dir();
    let manager = core_manager_at(&dir);
    let provider = manager.provider();
    // Check the signed requirement before writing anything or changing the running service.
    // Keep using this release and client for every mirror attempt.
    let release = resolve_stable(&client, provider.provider_name(), GITHUB_USER_AGENT).await?;
    release.ensure_ui_compatible(&app.package_info().version)?;
    let latest_version = release.version.clone();

    if read_zapret_status(state.inner()).running {
        privileges::require("core")?;
    }
    privileges::writable(&dir)?;
    if let Some(parent) = dir.parent() { privileges::writable(parent)?; }
    let installation = CoreInstallation::new(&dir)?;
    installation.prepare(provider)?;
    if provider.is_installed() {
        match compare_versions(&provider.local_version(), &latest_version) {
            CoreUpdateStatus::Ahead | CoreUpdateStatus::Unknown => {
                return Err(
                    "The installed core cannot be safely updated to this stable release".into(),
                )
            }
            CoreUpdateStatus::UpToDate => {
                return Ok(CoreUpdateResult {
                    status: "up_to_date",
                    restart_attempted: false,
                    restarted: false,
                    ipset_updated: false,
                    warnings: Vec::new(),
                })
            }
            _ => {}
        }
    }
    let temp_parent = std::env::temp_dir();
    let temp_dir = temp_parent.join(format!(
        ".zapret-ui-core-download-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| format!("System clock error: {e}"))?
            .as_nanos()
    ));

    // Create temp directory
    std::fs::create_dir_all(&temp_dir).map_err(|e| format!("Failed to create temp dir: {}", e))?;
    let _download_cleanup = OwnedDirectoryCleanup::new(
        temp_dir.clone(),
        temp_parent.canonicalize().map_err(|e| e.to_string())?,
        ".zapret-ui-core-download-",
    );

    window.emit("download-progress", 5).ok();

    window.emit("download-progress", 10).ok();
    let zip_path = temp_dir.join("update.zip");
    use futures_util::StreamExt;
    let mut selected = None;
    for artifact in &release.artifacts {
        let _ = std::fs::remove_file(&zip_path);
        let response = match client.get(&artifact.url).send().await {
            Ok(response) if response.status().is_success() => response,
            _ => continue,
        };
        let mut file = std::fs::File::create(&zip_path)
            .map_err(|e| format!("Failed to create update archive: {e}"))?;
        let mut stream = response.bytes_stream();
        let mut failed = false;
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => {
                    use std::io::Write;
                    if file.write_all(&bytes).is_err() {
                        failed = true;
                        break;
                    }
                }
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        drop(file);
        if failed {
            continue;
        }
        let actual = sha256_file(&zip_path)?;
        let expected = match &artifact.checksum {
            Checksum::Sha256(value) => value,
            Checksum::Md5(_) => continue,
        };
        if actual == *expected {
            selected = Some((artifact.url.clone(), Checksum::Sha256(actual)));
            break;
        }
        let _ = std::fs::remove_file(&zip_path);
        eprintln!("Core artifact checksum mismatch: {}", artifact.url);
    }
    let (source_url, verified_checksum) = selected
        .map(|(url, checksum)| (Some(url), checksum))
        .ok_or_else(|| "No stable core artifact could be downloaded and verified".to_string())?;

    // Extraction
    window.emit("download-progress", 92).ok();
    let staging = installation.create_staging()?;
    let _staging_cleanup = OwnedDirectoryCleanup::new(
        staging.clone(),
        staging
            .parent()
            .ok_or_else(|| "Staging has no parent".to_string())?
            .to_path_buf(),
        ".binaries-staging-",
    );
    let extract_dir = staging.join("package");
    std::fs::create_dir(&extract_dir).map_err(|e| format!("Failed to prepare staging: {e}"))?;

    // Extract natively via the `zip` crate instead of calling
    // `Expand-Archive`. Every entry name is validated against `..`, absolute
    // paths, and drive-letter prefixes before it is written, preventing
    // zip-slip from placing files outside `extract_dir`.
    if let Err(error) = extract_zip_safely(&zip_path, &extract_dir) {
        installation.remove_owned_staging(&staging)?;
        return Err(error);
    }

    window.emit("download-progress", 95).ok();

    let mut extracted_folder = extract_dir.clone();
    if let Ok(entries) = std::fs::read_dir(&extract_dir) {
        let items: Vec<_> = entries.flatten().collect();
        if items.len() == 1 && items[0].path().is_dir() {
            extracted_folder = items[0].path();
        }
    }

    if let Err(error) = copy_dir_contents(&extracted_folder, &staging) {
        installation.remove_owned_staging(&staging)?;
        return Err(error);
    }
    std::fs::remove_dir_all(&extract_dir)
        .map_err(|e| format!("Cannot remove staging package directory: {e}"))?;
    if let Err(error) = installation.validate_and_manifest(
        &staging,
        &latest_version,
        source_url,
        Some(verified_checksum),
        core_manager_at(&staging).provider(),
    ) {
        installation.remove_owned_staging(&staging)?;
        return Err(error);
    }
    let mut installed_manifest = core::CoreManifest::read(&staging)?;
    installed_manifest.channel = Some(release.channel.clone());
    installed_manifest.write_atomic(&staging)?;
    installation.preserve_user_files(&dir, &staging)?;

    // Capture the exact runtime state only after the candidate is ready, just
    // before stopping anything managed by the application.
    let restart = restart_context(read_zapret_status(state.inner()), "update")?;
    let should_restart = restart.is_some();
    let engine_changed = manager.provider().winws_executable().file_name()
        != core_manager_at(&staging)
            .provider()
            .winws_executable()
            .file_name();
    let filters_status = get_filters_status();
    let traffic_monitor_was_running = state.traffic_monitor.is_running();
    if traffic_monitor_was_running {
        state
            .traffic_monitor
            .stop(&dir.join("bin").join("WinDivert.dll"));
    }
    if restart.is_some() {
        window.emit("core-update-phase", "stopping").ok();
        if let Err(error) = stop_zapret(state.clone()) {
            if traffic_monitor_was_running {
                let _ = start_traffic_monitor(app.clone(), state.clone());
            }
            installation.remove_owned_staging(&staging)?;
            return Err(format!("Cannot stop zapret before activation: {error}"));
        }
    }

    window.emit("core-update-phase", "activating").ok();
    let mut operation = (|| {
        installation.activate(&staging, manager.provider())?;
        if let Err(error) = set_game_filter(
            filters_status.game_filter,
            Some(filters_status.game_tcp_range),
            Some(filters_status.game_udp_range),
        )
        .and_then(|_| set_ipset_filter(filters_status.ipset))
        {
            installation
                .rollback(
                    manager.provider(),
                    core_manager_at(dir.with_file_name("binaries.previous")).provider(),
                )
                .map_err(|rollback| {
                    format!(
                        "Cannot restore filter settings ({error}); automatic rollback failed: {rollback}"
                    )
                })?;
            return Err(format!(
                "Cannot restore filter settings ({error}); automatic rollback completed"
            ));
        }
        Ok(())
    })();

    *FAKES_STATUS.lock_unpoisoned() = None;
    let mut warnings = Vec::new();
    let mut ipset_updated = false;
    if operation.is_ok() {
        window.emit("core-update-phase", "updating_ipset").ok();
        match update_ipset_list_inner().await {
            Ok(result) => ipset_updated = result.changed,
            Err(error) => warnings.push(format!("IPSet update failed: {error}")),
        }
    }

    if should_restart {
        window.emit("core-update-phase", "restarting").ok();
    }
    let restart_result = restart.map(|(strategy, mode)| {
        let changed = engine_changed && operation.is_ok();
        let result = (|| {
            let selected = if changed {
                strategy_after_engine_change(manager.provider(), &strategy)?
            } else {
                strategy.clone()
            };
            start_zapret(app.clone(), selected.clone(), mode.clone(), state.clone())?;
            if !selected.eq_ignore_ascii_case(&strategy) {
                warnings.push(format!("Strategy {strategy} is unavailable on the new core. Restarted using {selected}."));
            }
            Ok::<_, String>(())
        })();
        let Err(error) = result else { return Ok(()); };
        let message = format!("Cannot restart zapret after core update: {error}");
        if !changed || !installation.state().rollback_available {
            return Err(message);
        }
        let previous = core_manager_at(dir.with_file_name("binaries.previous"));
        let restore = stop_zapret(state.clone()).and_then(|_| {
            installation.rollback(manager.provider(), previous.provider()).map(|_| ())
        });
        operation = match restore {
            Ok(()) => Err(format!("{message}; previous core restored")),
            Err(error) => Err(format!("{message}; automatic rollback failed: {error}")),
        };
        *FAKES_STATUS.lock_unpoisoned() = None;
        start_zapret(app.clone(), strategy, mode, state.clone()).map(|_| ())
            .map_err(|e| format!("Cannot restart zapret after automatic rollback: {e}"))
    });
    if traffic_monitor_was_running {
        if let Err(monitor_error) = start_traffic_monitor(app.clone(), state.clone()) {
            if operation.is_ok() {
                warnings.push(format!(
                    "Core updated, but the traffic monitor could not restart: {monitor_error}"
                ));
            } else {
                operation = operation.map_err(|error| {
                    format!(
                        "{error}; traffic monitor could not restart after the failed update: {monitor_error}"
                    )
                });
            }
        }
    }
    match (operation, restart_result) {
        (Err(error), Some(Err(restart_error))) => Err(format!("{error}; {restart_error}")),
        (Err(error), _) => Err(error),
        (Ok(()), Some(Err(restart_error))) => {
            warnings.push(restart_error);
            window.emit("download-progress", 100).ok();
            window.emit("core-update-phase", "complete").ok();
            Ok(CoreUpdateResult {
                status: "updated",
                restart_attempted: true,
                restarted: false,
                ipset_updated,
                warnings,
            })
        }
        (Ok(()), _) => {
            window.emit("download-progress", 100).ok();
            window.emit("core-update-phase", "complete").ok();
            Ok(CoreUpdateResult {
                status: "updated",
                restart_attempted: should_restart,
                restarted: should_restart,
                ipset_updated,
                warnings,
            })
        }
    }
}

struct OwnedDirectoryCleanup {
    path: PathBuf,
    expected_parent: PathBuf,
    prefix: &'static str,
}

impl OwnedDirectoryCleanup {
    fn new(path: PathBuf, expected_parent: PathBuf, prefix: &'static str) -> Self {
        Self {
            path,
            expected_parent,
            prefix,
        }
    }
}

impl Drop for OwnedDirectoryCleanup {
    fn drop(&mut self) {
        if !self.path.exists() {
            return;
        }
        let actual_parent = self
            .path
            .parent()
            .and_then(|parent| parent.canonicalize().ok());
        let expected_parent = self.expected_parent.canonicalize().ok();
        let owned = actual_parent == expected_parent
            && self
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(self.prefix));
        let safe_type = std::fs::symlink_metadata(&self.path)
            .map(|metadata| !metadata.file_type().is_symlink())
            .unwrap_or(false);
        if owned && safe_type {
            if let Err(error) = std::fs::remove_dir_all(&self.path) {
                eprintln!(
                    "Cannot clean owned temporary directory {}: {error}",
                    self.path.display()
                );
            }
        } else {
            eprintln!(
                "Refusing to clean unverified temporary directory {}",
                self.path.display()
            );
        }
    }
}

#[cfg(test)]
mod temporary_cleanup_tests {
    #[test]
    fn only_component_update_notification_actions_open_updates() {
        use super::{is_update_notification_action, UPDATE_NOTIFICATION_ID};
        assert!(is_update_notification_action(
            Some(UPDATE_NOTIFICATION_ID),
            "tap"
        ));
        assert!(is_update_notification_action(
            Some(UPDATE_NOTIFICATION_ID),
            "view-updates"
        ));
        assert!(!is_update_notification_action(
            Some(UPDATE_NOTIFICATION_ID),
            "dismiss"
        ));
        assert!(!is_update_notification_action(Some(0), "tap"));
        assert!(!is_update_notification_action(None, "tap"));
    }
    use super::{
        game_filter_settings, manual_restart_target, replace_path_case_insensitive,
        restart_context, valid_game_filter_range, CoreOperationGuard, OwnedDirectoryCleanup,
        ZapretStatus, ELEVATED_PS_LAUNCH_COMMAND, STOP_ZAPRET_SERVICE_SCRIPT,
    };

    #[test]
    fn zapret_service_cleanup_is_targeted_and_non_blocking() {
        let script = STOP_ZAPRET_SERVICE_SCRIPT.to_ascii_lowercase();
        let kill = script.find("taskkill.exe").unwrap();
        let service_stop = script.find("sc.exe\" stop zapret").unwrap();

        assert!(
            kill < service_stop,
            "winws must be killed before SCM cleanup"
        );
        assert!(!script.contains("stop-service -name"));
        assert!(script.contains("queryex zapret"));
        assert!(script.contains("/pid $servicepid"));
        assert!(!script.contains("/im winws.exe"));
        assert!(!script.contains("windivert"));
        assert!(script.contains("$attempt -lt 20"));

        let launcher = ELEVATED_PS_LAUNCH_COMMAND.to_ascii_lowercase();
        assert!(launcher.contains("-passthru"));
        assert!(launcher.contains("exit $process.exitcode"));
    }

    #[test]
    fn renamed_install_paths_are_rewritten_case_insensitively() {
        let value = r#""C:\Program Files\ZAPRET UI\binaries\bin\winws.exe" --hostlist="C:\Program Files\Zapret UI\binaries\lists\user.txt""#;
        let updated = replace_path_case_insensitive(
            value,
            r"C:\Program Files\ZAPRET UI",
            r"C:\Program Files\Zapret",
        )
        .unwrap();
        assert_eq!(
            updated.matches(r"C:\Program Files\Zapret\binaries").count(),
            2
        );
        assert!(!updated.to_ascii_lowercase().contains("zapret ui"));
    }

    #[test]
    fn restart_context_preserves_service_and_temporary_modes() {
        for mode in ["service", "temporary"] {
            let context = restart_context(
                ZapretStatus {
                    running: true,
                    strategy: Some("ALT12".to_string()),
                    mode: Some(mode.to_string()),
                },
                "update",
            )
            .unwrap();
            assert_eq!(context, Some(("ALT12".to_string(), mode.to_string())));
        }
        assert_eq!(
            restart_context(
                ZapretStatus {
                    running: false,
                    strategy: None,
                    mode: None,
                },
                "update",
            )
            .unwrap(),
            None
        );
        assert!(restart_context(
            ZapretStatus {
                running: true,
                strategy: None,
                mode: Some("service".to_string()),
            },
            "update",
        )
        .unwrap_err()
        .contains("active strategy is unknown"));
    }

    #[test]
    fn manual_restart_uses_only_the_known_running_strategy_and_mode() {
        for mode in ["service", "temporary"] {
            assert_eq!(
                manual_restart_target(ZapretStatus {
                    running: true,
                    strategy: Some("general (ALT12)".into()),
                    mode: Some(mode.into()),
                })
                .unwrap(),
                ("general (ALT12)".into(), mode.into())
            );
        }
        for (running, strategy, mode) in [
            (false, Some("general"), Some("service")),
            (true, None, Some("service")),
            (true, Some("general"), None),
            (true, Some("general"), Some("unknown")),
        ] {
            assert!(manual_restart_target(ZapretStatus {
                running,
                strategy: strategy.map(str::to_string),
                mode: mode.map(str::to_string),
            })
            .is_err());
        }
    }

    #[test]
    fn core_operation_guard_rejects_overlap_and_resets_on_drop() {
        let guard = CoreOperationGuard::acquire().unwrap();
        assert!(CoreOperationGuard::acquire()
            .err()
            .unwrap()
            .contains("already in progress"));
        drop(guard);
        assert!(CoreOperationGuard::acquire().is_ok());
    }

    #[test]
    fn owned_temporary_directory_is_cleaned_during_error_unwind() {
        let temp_parent = std::env::temp_dir();
        let expected_parent = temp_parent.canonicalize().unwrap();
        for prefix in [".zapret-ui-core-download-", ".binaries-staging-"] {
            let path = temp_parent.join(format!("{prefix}test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir(&path).unwrap();
            let result: Result<(), &str> = {
                let _cleanup =
                    OwnedDirectoryCleanup::new(path.clone(), expected_parent.clone(), prefix);
                Err("simulated failure")
            };
            assert!(result.is_err());
            assert!(!path.exists());
        }
    }

    #[test]
    fn game_filter_reads_legacy_and_flowseal_1103_formats() {
        let path = std::env::temp_dir().join(format!("zapret-game-filter-{}", std::process::id()));
        std::fs::write(&path, "udp\n").unwrap();
        let legacy = game_filter_settings(&path);
        assert_eq!(legacy.mode, "udp");
        assert_eq!(legacy.tcp_range, "1024-65535");

        std::fs::write(
            &path,
            "mode=all\r\ntcp=27015-27020,28000\r\nudp=30000-30100\r\n",
        )
        .unwrap();
        let current = game_filter_settings(&path);
        assert_eq!(current.mode, "all");
        assert_eq!(current.tcp_range, "27015-27020,28000");
        assert_eq!(current.udp_range, "30000-30100");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn game_filter_rejects_invalid_port_ranges_and_uses_safe_defaults() {
        assert!(valid_game_filter_range("1,1024-65535"));
        for value in ["", "0", "65536", "100-99", "1,,2", "1-2-3", "abc"] {
            assert!(!valid_game_filter_range(value), "{value}");
        }
        let path =
            std::env::temp_dir().join(format!("zapret-game-filter-invalid-{}", std::process::id()));
        std::fs::write(&path, "mode=tcp\ntcp=0\nudp=bad\n").unwrap();
        let settings = game_filter_settings(&path);
        assert_eq!(settings.mode, "tcp");
        assert_eq!(settings.tcp_range, "1024-65535");
        assert_eq!(settings.udp_range, "1024-65535");
        let _ = std::fs::remove_file(path);
    }
}

#[tauri::command]
fn get_core_installation_state() -> Result<CoreInstallationState, String> {
    let dir = find_binaries_dir();
    let installation = CoreInstallation::new(&dir)?;
    let manager = core_manager_at(dir);
    if is_admin() {
        installation.prepare(manager.provider())?;
    }
    let mut state = installation.state();
    if state.current_version.is_none() && manager.provider().is_installed() {
        state.current_version = Some(manager.provider().local_version());
    }
    Ok(state)
}

#[tauri::command]
fn rollback_core_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<CoreInstallationState, String> {
    if read_zapret_status(state.inner()).running {
        privileges::require("core")?;
    }
    let _operation_guard = CoreOperationGuard::acquire()?;
    let dir = find_binaries_dir();
    privileges::writable(&dir)?;
    if let Some(parent) = dir.parent() { privileges::writable(parent)?; }
    let previous_dir = dir.with_file_name("binaries.previous");
    let installation = CoreInstallation::new(&dir)?;
    let active_manager = core_manager_at(&dir);
    installation.prepare(active_manager.provider())?;
    let filters = get_filters_status();
    let restart = restart_context(read_zapret_status(state.inner()), "rollback")?;
    let previous_manager = core_manager_at(&previous_dir);
    let engine_changed = active_manager.provider().winws_executable().file_name()
        != previous_manager.provider().winws_executable().file_name();
    let traffic_monitor_was_running = state.traffic_monitor.is_running();
    if traffic_monitor_was_running {
        state
            .traffic_monitor
            .stop(&dir.join("bin").join("WinDivert.dll"));
    }
    if restart.is_some() {
        if let Err(error) = stop_zapret(state.clone()) {
            if traffic_monitor_was_running {
                let _ = start_traffic_monitor(app.clone(), state.clone());
            }
            return Err(format!("Cannot stop zapret before rollback: {error}"));
        }
    }

    let operation = (|| {
        let result =
            installation.rollback(active_manager.provider(), previous_manager.provider())?;
        if let Err(error) = set_game_filter(
            filters.game_filter,
            Some(filters.game_tcp_range),
            Some(filters.game_udp_range),
        )
        .and_then(|_| set_ipset_filter(filters.ipset))
        {
            installation
                .rollback(
                    active_manager.provider(),
                    core_manager_at(&previous_dir).provider(),
                )
                .map_err(|restore| {
                    format!(
                        "Cannot restore settings after rollback ({error}); cannot undo rollback: {restore}"
                    )
                })?;
            return Err(format!(
                "Cannot restore settings after rollback ({error}); original core restored"
            ));
        }
        Ok(result)
    })();
    *FAKES_STATUS.lock_unpoisoned() = None;

    let restart_result = restart.map(|(strategy, mode)| {
        let selected = if operation.is_ok() && engine_changed {
            strategy_after_engine_change(active_manager.provider(), &strategy)
        } else {
            Ok(strategy)
        };
        selected
            .and_then(|selected| start_zapret(app.clone(), selected, mode, state.clone()))
            .map_err(|e| format!("Cannot restart zapret after rollback attempt: {e}"))
    });
    let monitor_restart_result = traffic_monitor_was_running
        .then(|| start_traffic_monitor(app.clone(), state).map(|_| ()))
        .transpose();
    match (operation, restart_result, monitor_restart_result) {
        (Ok(_), Some(Err(restart)), Err(monitor)) => Err(format!(
            "Core rollback completed, but zapret and the traffic monitor could not restart: {restart}; {monitor}"
        )),
        (Ok(_), _, Err(error)) => Err(format!(
            "Core rollback completed, but the traffic monitor could not restart: {error}"
        )),
        (Err(error), Some(Err(restart)), Err(monitor)) => Err(format!(
            "{error}; {restart}; traffic monitor could not restart: {monitor}"
        )),
        (Err(error), _, Err(monitor)) => Err(format!(
            "{error}; traffic monitor could not restart: {monitor}"
        )),
        (Ok(_), Some(Err(error)), _) => Err(error),
        (Err(error), Some(Err(restart)), _) => Err(format!("{error}; {restart}")),
        (result, _, _) => result,
    }
}

/// Recursively copies directory contents
fn copy_dir_contents(src: &std::path::Path, dst: &std::path::Path) -> Result<(), String> {
    for entry in std::fs::read_dir(src).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let file_name = entry.file_name();
        let dest_path = dst.join(&file_name);

        if path.is_dir() {
            std::fs::create_dir_all(&dest_path)
                .map_err(|e| format!("Failed to create directory {:?}: {}", dest_path, e))?;
            copy_dir_contents(&path, &dest_path)?;
        } else {
            if let Err(e) = std::fs::copy(&path, &dest_path) {
                // If it fails (likely due to lock), try to rename the locked destination file first
                let mut old_path = dest_path.clone();
                let new_name = format!("{}.old", file_name.to_str().unwrap_or("locked"));
                old_path.set_file_name(new_name);

                if std::fs::rename(&dest_path, &old_path).is_err() {
                    return Err(format!(
                        "Failed to copy file {:?} to {:?}: {}",
                        path, dest_path, e
                    ));
                }

                // Attempt copy again after rename
                std::fs::copy(&path, &dest_path).map_err(|e2| {
                    format!(
                        "Failed to copy file {:?} to {:?} after renaming: {}",
                        path, dest_path, e2
                    )
                })?;
            }
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct DiagnosticCheck {
    name: String,
    status: String, // "passed", "warning", "error"
    message: String,
    link: Option<String>,
}

#[derive(serde::Serialize)]
struct DiagnosticsResult {
    checks: Vec<DiagnosticCheck>,
    vpn_services: Option<String>,
}

/// Runs all diagnostic checks
#[tauri::command]
async fn run_diagnostics() -> Result<DiagnosticsResult, String> {
    let mut checks = Vec::new();
    let mut vpn_services: Option<String> = None;

    // 1. Base Filtering Engine check
    let bfe_check = windows_services::query_state("BFE");
    match bfe_check {
        Ok(state) => {
            if state == Some(windows_services::ServiceState::Running) {
                checks.push(DiagnosticCheck {
                    name: "Base Filtering Engine".to_string(),
                    status: "passed".to_string(),
                    message: "Service is running".to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Base Filtering Engine".to_string(),
                    status: "error".to_string(),
                    message: "Service is not running. This service is required for zapret to work"
                        .to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "Base Filtering Engine".to_string(),
                status: "error".to_string(),
                message: "Failed to check service status".to_string(),
                link: None,
            });
        }
    }

    // 2. Proxy check
    let proxy_check = Command::new(powershell_path())
        .args([
            "-NoProfile",
            "-Command",
            "$ErrorActionPreference = 'Stop'; [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false); $val = Get-ItemProperty -LiteralPath 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' -ErrorAction Stop; if ($val.ProxyEnable -eq 1) { if ([string]::IsNullOrWhiteSpace($val.ProxyServer)) { throw 'Missing proxy address' }; [Console]::Write('PROXY_ENABLED:' + $val.ProxyServer) } else { [Console]::Write('PROXY_DISABLED') }"
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output)
        .and_then(|out| diagnostic_probes::parse_proxy(&String::from_utf8_lossy(&out.stdout)).map(|proxy| proxy.map(str::to_owned)));
    match proxy_check {
        Ok(proxy) => {
            if let Some(proxy) = proxy {
                checks.push(DiagnosticCheck {
                    name: "System Proxy".to_string(),
                    status: "warning".to_string(),
                    message: format!("System proxy is enabled: {}. Make sure it's valid or disable it if you don't use a proxy", proxy),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "System Proxy".to_string(),
                    status: "passed".to_string(),
                    message: "No system proxy detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "System Proxy".to_string(),
                status: "warning".to_string(),
                message: "Failed to check system proxy".to_string(),
                link: None,
            });
        }
    }

    // 3. TCP timestamps check
    let tcp_check = Command::new(system32_tool("netsh.exe"))
        .args(["interface", "tcp", "dump"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output)
        .and_then(|out| {
            diagnostic_probes::parse_tcp_timestamps(&String::from_utf8_lossy(&out.stdout))
        });
    match tcp_check {
        Ok(state) => {
            if state == diagnostic_probes::TcpTimestamps::Enabled {
                checks.push(DiagnosticCheck {
                    name: "TCP Timestamps".to_string(),
                    status: "passed".to_string(),
                    message: "TCP timestamps are enabled".to_string(),
                    link: None,
                });
            } else if state == diagnostic_probes::TcpTimestamps::Disabled {
                checks.push(DiagnosticCheck {
                    name: "TCP Timestamps".to_string(),
                    status: "warning".to_string(),
                    message: "TCP timestamps are disabled. System settings were not changed."
                        .to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "TCP Timestamps".to_string(),
                    status: "passed".to_string(),
                    message: "TCP timestamps are allowed when requested by the peer".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "TCP Timestamps".to_string(),
                status: "warning".to_string(),
                message: "Failed to check TCP timestamps".to_string(),
                link: None,
            });
        }
    }

    // 4. Adguard check
    let adguard_check = Command::new(system32_tool("tasklist.exe"))
        .args(["/FI", "IMAGENAME eq AdguardSvc.exe", "/FO", "CSV", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output);
    match adguard_check {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.to_lowercase().contains("adguardsvc") {
                checks.push(DiagnosticCheck {
                    name: "Adguard".to_string(),
                    status: "error".to_string(),
                    message: "Adguard process found. Adguard may cause problems with Discord"
                        .to_string(),
                    link: Some(
                        "https://github.com/Flowseal/zapret-discord-youtube/issues/417".to_string(),
                    ),
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Adguard".to_string(),
                    status: "passed".to_string(),
                    message: "Adguard not detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "Adguard".to_string(),
                status: "warning".to_string(),
                message: "Failed to check Adguard".to_string(),
                link: None,
            });
        }
    }

    // 5. Killer services check
    let killer_check = Command::new(system32_tool("sc.exe"))
        .args(["query"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output);
    match killer_check {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.to_lowercase().contains("killer") {
                checks.push(DiagnosticCheck {
                    name: "Killer Network Service".to_string(),
                    status: "error".to_string(),
                    message: "Killer services found. Killer conflicts with zapret".to_string(),
                    link: Some("https://github.com/Flowseal/zapret-discord-youtube/issues/2512#issuecomment-2821119513".to_string()),
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Killer Network Service".to_string(),
                    status: "passed".to_string(),
                    message: "Killer services not detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "Killer Network Service".to_string(),
                status: "warning".to_string(),
                message: "Failed to check Killer services".to_string(),
                link: None,
            });
        }
    }

    // 6. Intel Connectivity check
    let intel_check = Command::new(system32_tool("sc.exe"))
        .args(["query"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output);
    match intel_check {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if stdout.contains("intel") && stdout.contains("connectivity") {
                checks.push(DiagnosticCheck {
                    name: "Intel Connectivity Network Service".to_string(),
                    status: "error".to_string(),
                    message: "Intel Connectivity Network Service found. It conflicts with zapret"
                        .to_string(),
                    link: Some(
                        "https://github.com/ValdikSS/GoodbyeDPI/issues/541#issuecomment-2661670982"
                            .to_string(),
                    ),
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Intel Connectivity Network Service".to_string(),
                    status: "passed".to_string(),
                    message: "Intel Connectivity service not detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "Intel Connectivity Network Service".to_string(),
                status: "warning".to_string(),
                message: "Failed to check Intel Connectivity".to_string(),
                link: None,
            });
        }
    }

    // 7. Check Point check
    let checkpoint_check = Command::new(system32_tool("sc.exe"))
        .args(["query"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output);
    match checkpoint_check {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if stdout.contains("tracsrvwrapper") || stdout.contains("epwd") {
                checks.push(DiagnosticCheck {
                    name: "Check Point".to_string(),
                    status: "error".to_string(),
                    message: "Check Point services found. Check Point conflicts with zapret"
                        .to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Check Point".to_string(),
                    status: "passed".to_string(),
                    message: "Check Point services not detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "Check Point".to_string(),
                status: "warning".to_string(),
                message: "Failed to check Check Point services".to_string(),
                link: None,
            });
        }
    }

    // 8. SmartByte check
    let smartbyte_check = Command::new(system32_tool("sc.exe"))
        .args(["query"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output);
    match smartbyte_check {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if stdout.contains("smartbyte") {
                checks.push(DiagnosticCheck {
                    name: "SmartByte".to_string(),
                    status: "error".to_string(),
                    message: "SmartByte services found. SmartByte conflicts with zapret"
                        .to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "SmartByte".to_string(),
                    status: "passed".to_string(),
                    message: "SmartByte services not detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "SmartByte".to_string(),
                status: "warning".to_string(),
                message: "Failed to check SmartByte services".to_string(),
                link: None,
            });
        }
    }

    // 9. VPN services check
    let vpn_check = Command::new(system32_tool("sc.exe"))
        .args(["query"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output);
    match vpn_check {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let vpn_lines: Vec<&str> = stdout
                .lines()
                .filter(|l| l.to_lowercase().contains("vpn"))
                .collect();
            if !vpn_lines.is_empty() {
                let services: Vec<String> = vpn_lines
                    .iter()
                    .filter_map(|l| l.split(':').nth(1))
                    .map(|s| s.trim().to_string())
                    .collect();
                vpn_services = Some(services.join(", "));
                checks.push(DiagnosticCheck {
                    name: "VPN Services".to_string(),
                    status: "warning".to_string(),
                    message: "VPN services found. Some VPNs can conflict with zapret".to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "VPN Services".to_string(),
                    status: "passed".to_string(),
                    message: "No VPN services detected".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "VPN Services".to_string(),
                status: "warning".to_string(),
                message: "Failed to check VPN services".to_string(),
                link: None,
            });
        }
    }

    // 10. DNS over HTTPS check
    let doh_check = Command::new(powershell_path())
        .args([
            "-NoProfile",
            "-Command",
            "$ErrorActionPreference = 'Stop'; $path = 'HKLM:\\SYSTEM\\CurrentControlSet\\Services\\Dnscache\\InterfaceSpecificParameters'; $count = 0; if (Test-Path -LiteralPath $path -ErrorAction Stop) { $count = @(Get-ChildItem -Recurse -LiteralPath $path -ErrorAction Stop | Get-ItemProperty -ErrorAction Stop | Where-Object { $_.DohFlags -gt 0 }).Count }; [Console]::Write('DOH:' + $count)"
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .and_then(diagnostic_probes::validate_output)
        .and_then(|out| diagnostic_probes::parse_doh_count(&String::from_utf8_lossy(&out.stdout)));
    match doh_check {
        Ok(count) => {
            if count == 0 {
                checks.push(DiagnosticCheck {
                    name: "Secure DNS".to_string(),
                    status: "warning".to_string(),
                    message: "Make sure you have configured secure DNS in a browser with some non-default DNS service provider. If you use Windows 11 you can configure encrypted DNS in the Settings to hide this warning".to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Secure DNS".to_string(),
                    status: "passed".to_string(),
                    message: "Secure DNS is configured".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "Secure DNS".to_string(),
                status: "warning".to_string(),
                message: "Failed to check DNS configuration".to_string(),
                link: None,
            });
        }
    }

    // 11. Hosts file check
    let hosts_path = std::path::Path::new(r"C:\Windows\System32\drivers\etc\hosts");
    if hosts_path.exists() {
        if let Ok(content) = std::fs::read_to_string(hosts_path) {
            let content_lower = content.to_lowercase();
            if content_lower.contains("youtube.com") || content_lower.contains("youtu.be") {
                checks.push(DiagnosticCheck {
                    name: "Hosts File".to_string(),
                    status: "warning".to_string(),
                    message: "Your hosts file contains entries for youtube.com or youtu.be. This may cause problems with YouTube access".to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "Hosts File".to_string(),
                    status: "passed".to_string(),
                    message: "No YouTube entries in hosts file".to_string(),
                    link: None,
                });
            }
        }
    }

    // 12. WinDivert check
    let windivert_check = windows_services::query_state("WinDivert");
    match windivert_check {
        Ok(state) => {
            if state == Some(windows_services::ServiceState::Running) {
                checks.push(DiagnosticCheck {
                    name: "WinDivert".to_string(),
                    status: "passed".to_string(),
                    message: "WinDivert driver is running".to_string(),
                    link: None,
                });
            } else if state.is_none() || state == Some(windows_services::ServiceState::Stopped) {
                checks.push(DiagnosticCheck {
                    name: "WinDivert".to_string(),
                    status: "passed".to_string(),
                    message: "WinDivert driver not active (will be started when needed)"
                        .to_string(),
                    link: None,
                });
            } else {
                checks.push(DiagnosticCheck {
                    name: "WinDivert".to_string(),
                    status: "warning".to_string(),
                    message: "WinDivert driver is not ready".to_string(),
                    link: None,
                });
            }
        }
        Err(_) => {
            checks.push(DiagnosticCheck {
                name: "WinDivert".to_string(),
                status: "warning".to_string(),
                message: "Failed to check WinDivert".to_string(),
                link: None,
            });
        }
    }

    Ok(DiagnosticsResult {
        checks,
        vpn_services,
    })
}

#[derive(serde::Serialize)]
struct SiteCheckResult {
    domain: String,
    dns_resolved_ips: Vec<String>,
    dns_status: String,
    dns_message: String,
    http_status: String,
    http_code: Option<u16>,
    http_message: String,
    ping_ms: Option<u32>,
    port: u16,
    is_zapret_running: bool,
}

#[tauri::command]
async fn check_site(domain: String, state: State<'_, AppState>) -> Result<SiteCheckResult, String> {
    let input = domain.trim();
    let url = reqwest::Url::parse(&if input.contains("://") { input.to_owned() } else { format!("https://{input}") })
        .map_err(|_| "site_checker_invalid_domain".to_string())?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err("site_checker_invalid_domain".into());
    }
    let domain_clean = url.host_str().ok_or("site_checker_invalid_domain")?.trim_matches(['[',']']).to_string();
    let port = url.port_or_known_default().ok_or("site_checker_invalid_domain")?;

    let status = get_zapret_status(state);
    let zapret_running = status.running;

    // 1. DNS Resolution
    let mut ips = Vec::new();
    let (dns_status, dns_message) = match tokio::time::timeout(std::time::Duration::from_secs(5), tokio::net::lookup_host((domain_clean.as_str(), port))).await {
        Ok(Ok(addrs)) => {
            for addr in addrs {
                let socket_addr: std::net::SocketAddr = addr;
                let ip_str = socket_addr.ip().to_string();
                if !ips.contains(&ip_str) {
                    ips.push(ip_str);
                }
            }
            if ips.is_empty() {
                ("error".to_string(), "No IP addresses resolved".to_string())
            } else {
                ("ok".to_string(), format!("Resolved {} IPs", ips.len()))
            }
        }
        Ok(Err(e)) => ("error".to_string(), format!("DNS resolution failed: {}", e)),
        Err(_) => ("error".to_string(), "DNS timeout".to_string()),
    };

    // 2. TCP connection test (Ping)
    let mut ping_ms = None;
    let start = std::time::Instant::now();
    if !ips.is_empty() {
        let connections = async {
            for ip in &ips {
                if let Ok(ip) = ip.parse::<std::net::IpAddr>() {
                    if let Ok(Ok(_)) = tokio::time::timeout(std::time::Duration::from_millis(900), tokio::net::TcpStream::connect(std::net::SocketAddr::new(ip, port))).await { return true; }
                }
            }
            false
        };
        if matches!(tokio::time::timeout(std::time::Duration::from_secs(3), connections).await, Ok(true)) { ping_ms = Some(start.elapsed().as_millis() as u32); }
    }
    let (http_status, http_code, http_message) = if ips.is_empty() {
        ("error".into(), None, "DNS resolution failed".into())
    } else {
        let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).build().map_err(|e| e.to_string())?;
        match client.get(url).send().await {
            Ok(response) => {
                let code = response.status().as_u16();
                (if code >= 400 { "http_error" } else { "accessible" }.into(), Some(code), String::new())
            }
            Err(e) => ("blocked".into(), None, if e.is_timeout() { "timeout" } else { "connection_failed" }.into()),
        }
    };

    Ok(SiteCheckResult {
        domain: domain_clean,
        dns_resolved_ips: ips,
        dns_status,
        dns_message,
        http_status,
        http_code,
        http_message,
        ping_ms,
        port,
        is_zapret_running: zapret_running,
    })
}

/// Clears Discord cache
#[tauri::command]
fn clear_discord_cache() -> Result<String, String> {
    let mut messages = Vec::new();

    // Check if Discord is running and close it
    let discord_processes = ["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe"];
    let mut discord_was_running = false;

    for process in &discord_processes {
        let check_output = Command::new("tasklist")
            .args([
                "/FI",
                &format!("IMAGENAME eq {}", process),
                "/FO",
                "CSV",
                "/NH",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        if let Ok(out) = check_output {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if stdout.to_lowercase().contains(&process.to_lowercase()) {
                discord_was_running = true;
                messages.push(format!("Discord is running, closing {}...", process));

                // Kill the process
                let _ = Command::new(system32_tool("taskkill.exe"))
                    .args(["/F", "/IM", process])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
            }
        }
    }

    if discord_was_running {
        // Wait a bit for Discord to close
        std::thread::sleep(std::time::Duration::from_millis(1000));
        messages.push("Discord was successfully closed".to_string());
    }

    // Discord cache is in APPDATA (Roaming), not LOCALAPPDATA
    let appdata = std::env::var("APPDATA").map_err(|_| "Could not find APPDATA".to_string())?;

    let discord_paths = [
        format!("{}\\discord\\Cache", appdata),
        format!("{}\\discord\\Code Cache", appdata),
        format!("{}\\discord\\GPUCache", appdata),
        format!("{}\\DiscordPTB\\Cache", appdata),
        format!("{}\\DiscordPTB\\Code Cache", appdata),
        format!("{}\\DiscordPTB\\GPUCache", appdata),
        format!("{}\\DiscordCanary\\Cache", appdata),
        format!("{}\\DiscordCanary\\Code Cache", appdata),
        format!("{}\\DiscordCanary\\GPUCache", appdata),
    ];

    let mut cleared = 0;

    for path_str in &discord_paths {
        let path = std::path::Path::new(path_str);
        if path.exists() {
            // Count items before deletion for the message
            let mut items_deleted = 0;
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let _ = std::fs::remove_dir_all(entry.path());
                    items_deleted += 1;
                }
            }

            if items_deleted > 0 {
                cleared += 1;
                messages.push(format!("Successfully deleted {}", path_str));
            }
        }
    }

    if cleared > 0 || discord_was_running {
        Ok(messages.join("\n"))
    } else {
        Ok("No Discord cache found to clear".to_string())
    }
}

/// Checks if running with administrator privileges
#[tauri::command]
fn check_admin_privileges() -> Result<bool, String> {
    Ok(is_admin())
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct TestResult {
    config: String,
    status: String, // "success", "partial", "failed"
    http_ok: i32,
    http_error: i32,
    ping_ok: i32,
    ping_fail: i32,
    #[serde(default)]
    avg_ping_ms: i32,
    #[serde(default)]
    score: i32,
    #[serde(default)]
    targets: Vec<strategy_test::TargetResult>,
    #[serde(default)]
    incomplete: bool,
}

impl TestResult {
    fn failed(config: String) -> Self {
        Self::from_counts(config, 0, 1, 0, 1, 0)
    }

    fn from_counts(
        config: String,
        http_ok: i32,
        http_error: i32,
        ping_ok: i32,
        ping_fail: i32,
        avg_ping_ms: i32,
    ) -> Self {
        let status = if http_error == 0 && ping_fail == 0 {
            "success"
        } else if http_ok > http_error {
            "partial"
        } else {
            "failed"
        };
        let score = http_ok * 10 + ping_ok - http_error * 20 - ping_fail * 2;
        Self {
            config,
            status: status.to_string(),
            http_ok,
            http_error,
            ping_ok,
            ping_fail,
            avg_ping_ms,
            score,
            targets: Vec::new(),
            incomplete: false,
        }
    }

    /// Combines the two independent test suites without letting a longer suite
    /// outweigh the other one merely because it has more endpoints.
    fn from_combined(standard: Self, dpi: Self) -> Self {
        let config = standard.config.clone();
        let mut result = Self::from_counts(
            config,
            standard.http_ok + dpi.http_ok,
            standard.http_error + dpi.http_error,
            standard.ping_ok,
            standard.ping_fail,
            standard.avg_ping_ms,
        );
        let rate = |ok: i32, error: i32| {
            let total = ok + error;
            if total > 0 {
                ok * 100 / total
            } else {
                0
            }
        };
        // Standard HTTP, DPI and TCP reachability each contribute a fixed
        // share, so the ranking remains stable if DPI Checkers changes size.
        let standard_http = rate(standard.http_ok, standard.http_error);
        let dpi_http = rate(dpi.http_ok, dpi.http_error);
        let ping = rate(standard.ping_ok, standard.ping_fail);
        result.score = standard_http * 6 + dpi_http * 3 + ping;
        result.targets = standard.targets;
        result.targets.extend(dpi.targets);
        result
    }
}

#[derive(serde::Serialize)]
#[allow(dead_code)]
struct TestProgress {
    current: usize,
    total: usize,
    config_name: String,
}

#[derive(serde::Serialize)]
struct PrecheckTestsResult {
    service_installed: bool,
    service_running: bool,
    winws_running: bool,
    is_admin: bool,
    strategies_count: usize,
}

/// Pre-flight проверка перед запуском тестов: какие есть блокеры.
/// Фронт решает, что предложить пользователю (остановить, удалить службу,
/// first-run скачивание стратегий).
#[tauri::command]
fn precheck_tests() -> PrecheckTestsResult {
    let strategies_count = core_manager()
        .provider()
        .strategies()
        .map(|strategies| strategies.len())
        .unwrap_or(0);

    PrecheckTestsResult {
        service_installed: is_zapret_service_installed(),
        service_running: is_zapret_service_running(),
        winws_running: is_winws_running(),
        is_admin: is_admin(),
        strategies_count,
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTestResults {
    timestamp: String, // ISO 8601
    test_type: String,
    best: Option<String>,
    #[serde(default)]
    core_version: Option<String>,
    #[serde(default)]
    selected_strategy: Option<String>,
    results: Vec<TestResult>,
}

fn test_results_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data dir: {}", e))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("Failed to create app data dir: {}", e))?;
    Ok(dir.join("test_results.json"))
}

#[tauri::command]
fn save_test_results(app: tauri::AppHandle, payload: SavedTestResults) -> Result<(), String> {
    let path = ui_preferences::path(&app, "test_history.json")?;
    let mut history: Vec<SavedTestResults> = ui_preferences::read_json(&path)?.unwrap_or_else(|| {
        load_legacy_test_results(&app).into_iter().collect()
    });
    history.retain(|item| item.timestamp != payload.timestamp);
    history.insert(0, payload);
    history.truncate(10);
    ui_preferences::write_json(&path, &history)
}
fn load_legacy_test_results(app: &tauri::AppHandle) -> Option<SavedTestResults> {
    ui_preferences::read_json(&test_results_path(app).ok()?).ok().flatten()
}
#[tauri::command]
fn load_test_history(app: tauri::AppHandle) -> Result<Vec<SavedTestResults>, String> {
    Ok(ui_preferences::read_json(&ui_preferences::path(&app, "test_history.json")?)?.unwrap_or_else(|| load_legacy_test_results(&app).into_iter().collect()))
}
#[tauri::command]
fn load_test_results(app: tauri::AppHandle) -> Option<SavedTestResults> {
    let history = load_test_history(app).ok()?;
    let index = history.iter().position(|report| report.selected_strategy.is_none()).unwrap_or(0);
    history.into_iter().nth(index)
}
#[tauri::command]
fn export_test_report(content: String, format: String) -> Result<bool, String> {
    if !matches!(format.as_str(), "txt" | "csv") || content.len() > 32 * 1024 * 1024 { return Err("Invalid report".into()); }
    let path = rfd::FileDialog::new().add_filter("Report", &[format.as_str()]).set_file_name(format!("zapret-report.{format}")).save_file();
    if let Some(path) = path { std::fs::write(path, content).map_err(|e| e.to_string())?; Ok(true) } else { Ok(false) }
}

/// Cancels a running test process
#[tauri::command]
fn cancel_tests(app: tauri::AppHandle) {
    strategy_test::cancel(&app);
}

/// Runs strategy checks without BAT or PowerShell scripts.
#[tauri::command]
async fn run_tests(
    app: tauri::AppHandle,
    test_type: String,
    test_mode: String,
    strategy: Option<String>,
) -> Result<Vec<TestResult>, String> {
    privileges::require("tests")?;
    let dir = find_binaries_dir();
    ensure_strategy_user_lists(&dir)?;
    let manager = core_manager_at(&dir);
    let filters = get_filters_status();
    strategy_test::run(
        &app,
        &dir,
        manager.provider(),
        &test_type,
        if test_mode == "selected" { Some(strategy.as_deref().ok_or("wizard_no_strategies")?) } else { None },
        &GameFilterSettings {
            mode: filters.game_filter,
            tcp_range: filters.game_tcp_range,
            udp_range: filters.game_udp_range,
        },
    )
    .await
}

#[tauri::command]
async fn update_tray_translations(
    translations: TrayTranslations,
    app: tauri::AppHandle,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || apply_tray_translations(&app, translations))
        .await.map_err(|error| error.to_string())
}

fn apply_tray_translations(app: &tauri::AppHandle, translations: TrayTranslations) {
    let state = app.state::<AppState>();
    {
        let mut lock = state.translations.lock_unpoisoned();
        *lock = Some(translations.clone());
    }

    // Update labels that don't depend on status
    let quit_item = state.quit_item.lock_unpoisoned().clone();
    if let Some(mi) = quit_item {
        let _ = mi.set_text(&translations.exit);
    }
    let show_item = state.show_item.lock_unpoisoned().clone();
    if let Some(mi) = show_item {
        let _ = mi.set_text(&translations.show);
    }
    let updates_item = state.updates_item.lock_unpoisoned().clone();
    if let Some(mi) = updates_item {
        let _ = mi.set_text(&translations.updates);
    }
    let strategies_submenu = state.strategies_submenu.lock_unpoisoned().clone();
    if let Some(mi) = strategies_submenu {
        let _ = mi.set_text(&translations.change_strategy);
    }

    refresh_tray_menu(app);
}


fn run_tray_action(app: &tauri::AppHandle, id: &str) -> Result<(), String> {
    match id {
        "quit" => {
            graceful_exit(app);
        }
        "show" => {
            if let Some(window) = app
                .get_webview_window("setup")
                .or_else(|| app.get_webview_window("main"))
            {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }
        "toggle" => {
            let state = app.state::<AppState>();
            let status = read_zapret_status(state.inner());
            if status.running {
                stop_zapret(state)?;
            } else {
                let last = state.last_strategy.lock_unpoisoned().clone();
                let available = get_strategies().unwrap_or_default();
                let strategy = last
                    .or(status.strategy)
                    .or_else(|| available.first().cloned());
                if let Some(s) = strategy {
                    start_zapret(app.clone(), s, "service".to_string(), state)?;
                }
            }
            refresh_tray_menu(app);
        }
        "warp_toggle" => refresh_warp_tray(app, true),
        "updates" => {
            request_updates_window(app);
        }
        id if id.starts_with("strat_") => {
            let strategy = &id[6..];
            let state = app.state::<AppState>();
            start_zapret(
                app.clone(),
                strategy.to_string(),
                "service".to_string(),
                state,
            )?;
            refresh_tray_menu(app);
        }
        _ => return Err(format!("Unknown tray action: {id}")),
    }
    Ok(())
}

#[tauri::command]
async fn tray_action(app: tauri::AppHandle, action: String) -> Result<(), String> {
    // Service/UAC waits and native menu dispatch must not occupy an async worker.
    tauri::async_runtime::spawn_blocking(move || {
        let result = run_tray_action(&app, &action);
        if result.is_ok() {
            if let Some(window) = app.get_webview_window("tray-menu") { let _ = window.hide(); }
        }
        result
    }).await.map_err(|error| error.to_string())?
}

#[tauri::command]
async fn tray_snapshot(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || tray_snapshot_blocking(&app))
        .await.map_err(|error| error.to_string())
}

fn tray_snapshot_blocking(app: &tauri::AppHandle) -> serde_json::Value {
    let state = app.state::<AppState>();
    let item = |slot: &Mutex<Option<tauri::menu::MenuItem<tauri::Wry>>>| {
        // Never hold a state lock while menu getters dispatch to the UI thread.
        let native_item = slot.lock_unpoisoned().clone();
        native_item.map(|i| serde_json::json!({
            "text": i.text().unwrap_or_default(), "enabled": i.is_enabled().unwrap_or(false)
        })).unwrap_or(serde_json::Value::Null)
    };
    let status = get_zapret_status(state.clone());
    let strategy_name = status.strategy.clone().or_else(|| state.last_strategy.lock_unpoisoned().clone());
    serde_json::json!({
        "status": item(&state.status_item), "strategy": item(&state.strategy_item),
        "toggle": item(&state.toggle_item), "warp_status": item(&state.warp_status_item),
        "warp_toggle": item(&state.warp_toggle_item),
        "zapret_active": status.running,
        "strategy_name": strategy_name,
        "warp_active": state.warp_tray_connected.load(Ordering::Acquire),
        "warp_busy": state.warp_tray_busy.load(Ordering::Acquire),
        "strategies": get_strategies().unwrap_or_default()
    })
}

fn show_tray_popup(app: &tauri::AppHandle, point: tauri::PhysicalPosition<f64>) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window("tray-menu") else { return Ok(()) };
    if window.is_visible()? { window.hide()?; return Ok(()) }
    if let Some(monitor) = window.monitor_from_point(point.x, point.y)? {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let width = (272.0 * scale) as u32;
        let height = (264.0 * scale) as u32;
        let width = width.min(area.size.width);
        let height = height.min(area.size.height);
        window.set_size(tauri::PhysicalSize::new(width, height))?;
        let gap = (8.0 * scale) as i32;
        let x = (point.x as i32 - width as i32).clamp(area.position.x, area.position.x + area.size.width as i32 - width as i32);
        let y = (point.y as i32 - height as i32 - gap).clamp(area.position.y, area.position.y + area.size.height as i32 - height as i32);
        window.set_position(tauri::PhysicalPosition::new(x, y))?;
    }
    window.emit("tray-opening", ())?;
    // The frontend shows only after refreshing theme and labels, avoiding a stale frame.
    Ok(())
}

fn refresh_tray_menu(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    // Native menu setters synchronously dispatch to the UI thread. Release the
    // translations mutex first: UI callbacks also read/update translations.
    let translations = state.translations.lock_unpoisoned().clone();
    let Some(trans) = translations else { return };
    let status = get_zapret_status(state.clone());
    refresh_warp_tray(app, false);

    let status_mi = state.status_item.lock_unpoisoned().clone();
    if let Some(mi) = status_mi {
        let status_text = if status.running {
            &trans.status_on
        } else {
            &trans.status_off
        };
        let text = format!("{}{}", trans.status_prefix, status_text);
        let _ = mi.set_text(text);
    }

    let strategy_mi = state.strategy_item.lock_unpoisoned().clone();
    if let Some(mi) = strategy_mi {
        let text = format!(
            "{}{}",
            trans.strategy_prefix,
            status.strategy.as_deref().unwrap_or("---")
        );
        let _ = mi.set_text(text);
    }

    let toggle_mi = state.toggle_item.lock_unpoisoned().clone();
    if let Some(mi) = toggle_mi {
        let text = if status.running {
            &trans.toggle_off
        } else {
            &trans.toggle_on
        };
        let _ = mi.set_text(text);
    }
}

fn refresh_warp_tray(app: &tauri::AppHandle, toggle: bool) {
    let state = app.state::<AppState>();
    if state.warp_tray_busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let trans = state.translations.lock_unpoisoned().clone();
        let item = state.warp_toggle_item.lock_unpoisoned().clone();
        if let Some(item) = &item {
            let _ = item.set_enabled(false);
            if let Some(t) = &trans {
                let _ = item.set_text(&t.warp_loading);
            }
        }
        let mut result = providers::warp::get_warp_status().await;
        for _ in 0..10 {
            if !matches!(&result, Err(e) if e.code == "warp_busy") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            result = providers::warp::get_warp_status().await;
        }
        if toggle {
            if let Ok(status) = &result {
                if status.installed && status.error.is_none() {
                    let disconnect = status.connected;
                    result = if disconnect {
                        providers::warp::disconnect_warp().await
                    } else {
                        providers::warp::connect_warp().await
                    };
                    for _ in 0..10 {
                        if !matches!(&result, Err(e) if e.code == "warp_busy") {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        result = if disconnect {
                            providers::warp::disconnect_warp().await
                        } else {
                            providers::warp::connect_warp().await
                        };
                    }
                }
            }
        }
        state.warp_tray_connected.store(
            matches!(&result, Ok(status) if status.installed && status.connected && status.error.is_none()),
            Ordering::Release,
        );
        let (label, action, enabled) = match (&result, &trans) {
            (Ok(s), Some(t)) if s.error.is_none() => (
                format!(
                    "WARP: {}",
                    if !s.installed {
                        &t.warp_missing
                    } else if s.connected {
                        &t.status_on
                    } else {
                        &t.status_off
                    }
                ),
                if s.connected {
                    t.warp_off.clone()
                } else {
                    t.warp_on.clone()
                },
                s.installed,
            ),
            (_, Some(t)) => {
                let detail = match &result {
                    Err(e) => Some(e),
                    Ok(s) => s.error.as_ref(),
                }
                .map(|e| e.detail.chars().take(120).collect::<String>())
                .unwrap_or_default();
                (
                    format!("WARP: {} — {}", t.warp_error, detail),
                    t.warp_on.clone(),
                    false,
                )
            }
            _ => ("WARP: ---".into(), "Connect WARP".into(), false),
        };
        let warp_status_item = state.warp_status_item.lock_unpoisoned().clone();
    if let Some(mi) = warp_status_item {
            let _ = mi.set_text(label);
        }
        if let Some(mi) = item {
            let _ = mi.set_text(action);
            let _ = mi.set_enabled(enabled);
        }
        if let Err(error) = result {
            eprintln!("WARP tray: {}", error.detail);
        }
        state.warp_tray_busy.store(false, Ordering::Release);
    });
}

#[tauri::command]
fn exit_app(app: tauri::AppHandle) {
    graceful_exit(&app);
}

fn graceful_exit(app: &tauri::AppHandle) {
    if EXIT_IN_PROGRESS.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = ui_preferences::save_window(app);

    let state = app.state::<AppState>();
    let dll_path = find_binaries_dir().join("bin").join("WinDivert.dll");
    state.traffic_monitor.stop(&dll_path);
    stop_zapret_on_exit(state);
    telegram::shutdown(app);
    let _ = providers::warp::applications::shutdown();
    if let Err(error) = providers::warp::sites::shutdown() {
        eprintln!("Failed to restore browser proxy: {}", error.detail);
    }
    if let Some(window) = app.get_webview_window("main") {
        if let Err(error) = window.destroy() {
            eprintln!("Failed to destroy main WebView window during shutdown: {error}");
        }
    }
    app.exit(0);
}

// ─── Entry point ──────────────────────────────────────────────────────────────

#[tauri::command]
async fn open_setup_window(
    app: tauri::AppHandle,
    repeat: bool,
    clear_lists: bool,
) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("setup") {
        window.set_focus().map_err(|e| e.to_string())?;
        return Ok(());
    }
    let url = format!("index.html?setup=1&repeat={repeat}&clearLists={clear_lists}");
    let (width, height) = (880.0, 740.0);
    let setup = tauri::WebviewWindowBuilder::new(&app, "setup", tauri::WebviewUrl::App(url.into()))
        .title("Zapret — Setup")
        .inner_size(width, height)
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .center()
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    let monitor = app
        .get_webview_window("main")
        .and_then(|main| main.current_monitor().ok().flatten())
        .or_else(|| setup.current_monitor().ok().flatten());
    if let Some(monitor) = monitor {
        let placement = setup.set_position(monitor.work_area().position).and_then(|()| {
            place_window_in_work_area(&setup, &monitor, (width * monitor.scale_factor()).round() as u32, height)
        });
        if let Err(error) = placement {
            eprintln!("Could not fit setup window to the monitor: {error}");
        }
    }
    Ok(())
}

#[tauri::command]
fn setup_window_ready(app: tauri::AppHandle) -> Result<(), String> {
    let setup = app
        .get_webview_window("setup")
        .ok_or("Setup window is missing")?;
    setup.show().map_err(|e| e.to_string())?;
    if let Some(main) = app.get_webview_window("main") {
        main.hide().map_err(|e| e.to_string())?;
    }
    setup.set_focus().map_err(|e| e.to_string())
}

#[tauri::command]
fn finish_setup_window(app: tauri::AppHandle) -> Result<(), String> {
    if let Some(setup) = app.get_webview_window("setup") {
        setup.destroy().map_err(|e| e.to_string())?;
    }
    app.emit_to("main", "setup-finished", ())
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn get_tunnel_installations(settings: State<'_, tunnels::Store>) -> serde_json::Value {
    serde_json::json!({
        "settings": &*settings.lock_unpoisoned(),
        "warp": providers::warp::discover().is_some(),
        "wiresock": providers::wiresock::is_installed(),
    })
}

#[tauri::command]
fn fit_initial_window_height(window: tauri::WebviewWindow, height: u32) -> tauri::Result<()> {
    if window.label() != "main" || window.is_visible()? || window.is_maximized()? {
        return Ok(());
    }
    if ui_preferences::restore_window(&window)? { return Ok(()); }
    if let Some(monitor) = window.current_monitor()? {
        let width = window.inner_size()?.width;
        let minimum = window_config(window.app_handle()).min_height.unwrap_or(1.0);
        let height = f64::from(height).max(minimum);
        place_window_in_work_area(&window, &monitor, width, height)?;
    }
    Ok(())
}

fn window_config(app: &tauri::AppHandle) -> &tauri::utils::config::WindowConfig {
    &app.config().app.windows[0]
}

fn place_window_in_work_area(
    window: &tauri::WebviewWindow,
    monitor: &tauri::Monitor,
    width: u32,
    height: f64,
) -> tauri::Result<()> {
    let area = monitor.work_area();
    let width = width.min(area.size.width).max(1);
    let height = ((height * monitor.scale_factor()).ceil() as u32)
        .min(area.size.height)
        .max(1);
    window.set_size(tauri::PhysicalSize::new(width, height))?;
    window.set_position(tauri::PhysicalPosition::new(
        area.position.x + (area.size.width.saturating_sub(width) / 2) as i32,
        area.position.y + (area.size.height.saturating_sub(height) / 2) as i32,
    ))
}

fn prepare_main_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    let cursor_monitor = window
        .cursor_position()
        .ok()
        .and_then(|point| window.monitor_from_point(point.x, point.y).ok().flatten());
    let monitor = if let Some(monitor) = cursor_monitor {
        Some(monitor)
    } else {
        window.current_monitor()?.or(window.primary_monitor()?)
    };
    let Some(monitor) = monitor else {
        return Ok(());
    };
    let area = monitor.work_area();
    let scale = monitor.scale_factor();
    let config = window_config(app);
    // Move the hidden window first so Windows applies the target monitor's DPI.
    window.set_position(area.position)?;
    let min_width = config
        .min_width
        .unwrap_or(1.0)
        .min(f64::from(area.size.width) / scale);
    let min_height = config
        .min_height
        .unwrap_or(1.0)
        .min(f64::from(area.size.height) / scale);
    window.set_min_size(Some(tauri::LogicalSize::new(min_width, min_height)))?;
    place_window_in_work_area(
        &window,
        &monitor,
        (config.width * scale).round() as u32,
        config.height,
    )
}

#[tauri::command]
fn show_app_window(app: tauri::AppHandle, force: bool) -> Result<(), String> {
    if app.get_webview_window("setup").is_some()
        || (!force && std::env::args().any(|arg| arg == "--autostart"))
    {
        return Ok(());
    }
    if let Some(main) = app.get_webview_window("main") {
        main.show().map_err(|e| e.to_string())?;
        main.set_focus().map_err(|e| e.to_string())?;
        let _ = ui_preferences::save_window(&app);
    }
    Ok(())
}

#[tauri::command]
fn notify_available_updates(
    app: tauri::AppHandle,
    title: String,
    body: String,
    action_label: Option<String>,
    open_updates: Option<bool>,
    show_notification: Option<bool>,
) -> Result<bool, String> {
    let main = app
        .get_webview_window("main")
        .ok_or("Main window unavailable")?;
    let hidden = !main.is_visible().map_err(|e| e.to_string())?
        || main.is_minimized().map_err(|e| e.to_string())?;
    if hidden && show_notification.unwrap_or(true) {
        let mut notification = app.notification().builder().title(title).body(body);
        if open_updates.unwrap_or(true) {
            use tauri_plugin_notification::{Action, ActionType};
            let action = Action::builder(
                "view-updates",
                action_label.unwrap_or_else(|| "View updates".into()),
            )
            .build();
            app.notification()
                .register_action_types(vec![ActionType::builder("component-updates")
                    .actions(vec![action])
                    .build()])
                .map_err(|e| e.to_string())?;
            notification = notification
                .id(UPDATE_NOTIFICATION_ID)
                .action_type_id("component-updates");
        }
        notification.show().map_err(|e| e.to_string())?;
    }
    Ok(hidden)
}

const UPDATE_NOTIFICATION_ID: i32 = 27001;
fn is_update_notification_action(id: Option<i32>, action: &str) -> bool {
    id == Some(UPDATE_NOTIFICATION_ID) && matches!(action, "tap" | "view-updates")
}
fn request_updates_window(app: &tauri::AppHandle) {
    app.state::<AppState>()
        .update_open_requested
        .store(true, Ordering::Release);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window("main") {
            let _ = window.show();
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        let _ = handle.emit_to("main", "open-updates", ());
    });
}

#[tauri::command]
fn take_update_open_request(state: State<'_, AppState>) -> bool {
    state.update_open_requested.swap(false, Ordering::AcqRel)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    if let Err(error) = privileges::accept_handoff() {
        eprintln!("Cannot complete elevation handoff: {error}");
        return;
    }
    #[cfg(windows)]
    {
        // Relaunch before acquiring the single-instance lock, so the elevated
        // child can start with the same arguments (including --autostart).
        match elevation::request_at_startup() {
            Ok(true) => return,
            Ok(false) => {}
            Err(error) if error.raw_os_error() == Some(1223) => {}
            Err(error) => eprintln!("Cannot start with administrator rights: {error}"),
        }
        let migration = if is_admin() {
            migrate_renamed_install_service_path()
        } else {
            Ok(())
        };
        if let Err(error) = migration {
            eprintln!("Cannot migrate renamed zapret service path: {error}");
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let _ = app
                .get_webview_window("setup")
                .or_else(|| app.get_webview_window("main"))
                .map(|w| {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                });
        }))
        .manage(telegram::TelegramState::default())
        .manage(AppState {
            running_winws_args: Arc::new(Mutex::new(None)),
            warp_status_item: Mutex::new(None),
            warp_toggle_item: Mutex::new(None),
            warp_tray_busy: AtomicBool::new(false),
            warp_tray_connected: AtomicBool::new(false),
            active_strategy: Mutex::new(None),
            zapret_status: Mutex::new(None),
            test_process_pid: Mutex::new(None),
            status_item: Mutex::new(None),
            strategy_item: Mutex::new(None),
            toggle_item: Mutex::new(None),
            quit_item: Mutex::new(None),
            show_item: Mutex::new(None),
            updates_item: Mutex::new(None),
            update_open_requested: AtomicBool::new(false),
            strategies_submenu: Mutex::new(None),
            tray_handle: Mutex::new(None),
            notification_shown: AtomicBool::new(false),
            last_strategy: Mutex::new(None),
            translations: Mutex::new(None),
            temp_process_child: Mutex::new(None),
            traffic_monitor: Arc::new(TrafficMonitor::default()),
        })
        .manage(automations::Store::default())
        .setup(|app| {
            tunnels::initialize(app.handle());
            if let Err(error) = prepare_main_window(app.handle()) {
                eprintln!("Cannot fit the main window to the monitor: {error}");
            }
            let notification_app = app.handle().clone();
            app.notification().on_action(move |event| {
                if is_update_notification_action(
                    event.notification().map(|n| n.id()),
                    event.action_id(),
                ) {
                    request_updates_window(&notification_app);
                }
            })?;
            if let Err(error) = providers::warp::control::initialize(app.path().app_data_dir()?) {
                eprintln!("Failed to initialize WARP automation: {}", error.detail);
            }
            if let Err(error) =
                providers::warp::applications::initialize(app.path().app_data_dir()?)
            {
                eprintln!(
                    "Failed to initialize WARP application rules: {}",
                    error.detail
                );
            }
            if let Err(error) = providers::warp::sites::initialize(app.path().app_data_dir()?) {
                eprintln!("Failed to initialize WARP site rules: {}", error.detail);
            }
            let is_autostart = std::env::args().any(|a| a == "--autostart");
            // Hide main window on --autostart so the app boots straight into tray
            if is_autostart {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.hide();
                }
            }

            let quit_i = MenuItemBuilder::with_id("quit", "Exit").build(app)?;
            let show_i = MenuItemBuilder::with_id("show", "Restore window").build(app)?;
            let updates_i = MenuItemBuilder::with_id("updates", "View updates").build(app)?;

            let status_info = MenuItemBuilder::with_id("status_info", "Status: ---")
                .enabled(false)
                .build(app)?;
            let strategy_info = MenuItemBuilder::with_id("strategy_info", "Strategy: ---")
                .enabled(false)
                .build(app)?;
            let toggle_i = MenuItemBuilder::with_id("toggle", "Turn On Zapret").build(app)?;
            let warp_status_i = MenuItemBuilder::with_id("warp_status", "WARP: ---")
                .enabled(false)
                .build(app)?;
            let warp_toggle_i = MenuItemBuilder::with_id("warp_toggle", "Connect WARP")
                .enabled(false)
                .build(app)?;

            // Сохраняем ссылки для динамического обновления
            {
                let state = app.state::<AppState>();
                *state.status_item.lock_unpoisoned() = Some(status_info.clone());
                *state.strategy_item.lock_unpoisoned() = Some(strategy_info.clone());
                *state.toggle_item.lock_unpoisoned() = Some(toggle_i.clone());
                *state.warp_status_item.lock_unpoisoned() = Some(warp_status_i.clone());
                *state.warp_toggle_item.lock_unpoisoned() = Some(warp_toggle_i.clone());
                *state.quit_item.lock_unpoisoned() = Some(quit_i.clone());
                *state.show_item.lock_unpoisoned() = Some(show_i.clone());
                *state.updates_item.lock_unpoisoned() = Some(updates_i.clone());
            }

            // Загружаем стратегии
            let strategies = get_strategies().unwrap_or_default();
            let mut strategies_menu_builder = SubmenuBuilder::new(app, "Change strategy");
            for s in strategies {
                strategies_menu_builder = strategies_menu_builder
                    .item(&MenuItemBuilder::with_id(format!("strat_{}", s), s).build(app)?);
            }
            let strategies_submenu = strategies_menu_builder.build()?;
            {
                let state = app.state::<AppState>();
                *state.strategies_submenu.lock_unpoisoned() = Some(strategies_submenu.clone());
            }

            let _menu = MenuBuilder::new(app)
                .item(&status_info)
                .item(&strategy_info)
                .separator()
                .item(&show_i)
                .item(&updates_i)
                .item(&toggle_i)
                .item(&strategies_submenu)
                .separator()
                .item(&warp_status_i)
                .item(&warp_toggle_i)
                .separator()
                .item(&quit_i)
                .build()?;

            let tray = TrayIconBuilder::with_id("main-tray")
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip(app.config().product_name.as_deref().unwrap_or("ZAPRET UI"))
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let app = app.clone();
                    let action = event.id.as_ref().to_string();
                    tauri::async_runtime::spawn_blocking(move || {
                        if let Err(error) = run_tray_action(&app, &action) {
                            if let Some(reason) = error.strip_prefix(privileges::ADMIN_REQUIRED) {
                                let _ = privileges::request_admin_from_tray(app.clone(), reason.into());
                            }
                            eprintln!("Tray action {action}: {error}");
                        }
                    });
                })
                .on_tray_icon_event(|tray, event| match event {
                    TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Left,
                        button_state: tauri::tray::MouseButtonState::Up,
                        ..
                    } => {
                        let app = tray.app_handle();
                        if let Some(window) = app
                            .get_webview_window("setup")
                            .or_else(|| app.get_webview_window("main"))
                        {
                            let _ = window.show();
                            let _ = window.set_focus();
                        }
                    }
                    TrayIconEvent::Click {
                        button: tauri::tray::MouseButton::Right,
                        button_state: tauri::tray::MouseButtonState::Up,
                        position,
                        ..
                    } => {
                        let app = tray.app_handle().clone();
                        tauri::async_runtime::spawn_blocking(move || refresh_tray_menu(&app));
                        if let Err(error) = show_tray_popup(tray.app_handle(), position) {
                            eprintln!("Tray popup: {error}");
                        }
                    }
                    _ => {}
                })
                .build(app)?;

            // The tray icon is a persistent control surface, whether or not
            // the main window is currently visible.
            {
                let state = app.state::<AppState>();
                let _ = tray.set_visible(true);
                *state.tray_handle.lock_unpoisoned() = Some(tray);
            }

            // Первоначальное обновление меню и детекция запущенной стратегии
            {
                let state = app.state::<AppState>();
                let status = get_zapret_status(state.clone());
                if status.running {
                    if let Some(s) = status.strategy {
                        *state.last_strategy.lock_unpoisoned() = Some(s);
                    }
                }
                refresh_tray_menu(app.handle());
            }

            tauri::WebviewWindowBuilder::new(app, "tray-menu", tauri::WebviewUrl::App("tray.html".into()))
                .title("ZAPRET UI").inner_size(272.0, 264.0)
                .visible(false).focused(false).decorations(false).resizable(false)
                .maximizable(false).minimizable(false).skip_taskbar(true)
                .always_on_top(true).shadow(true).build()?;

            let automation_app = app.handle().clone();
            std::thread::spawn(move || {
                if let Err(error) = privileges::resume_routing() {
                    eprintln!("Cannot restore proxy routing after elevation: {error}");
                }
                automations::start(automation_app);
            });

            // The Telegram Proxy preference belongs to the application lifecycle,
            // not to a particular Zapret service start. Run it in the background
            // so a slow or failed local proxy launch never delays the UI startup.
            let telegram_app = app.handle().clone();
            std::thread::spawn(move || {
                if let Err(error) = telegram::start_on_app_launch_if_configured(&telegram_app) {
                    eprintln!("Failed to start Telegram Proxy on application launch: {error}");
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "tray-menu" {
                match event {
                    tauri::WindowEvent::Focused(false) => { let _ = window.hide(); }
                    tauri::WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); let _ = window.hide(); }
                    _ => {}
                }
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "setup" {
                    api.prevent_close();
                    let _ = window.emit("setup-close-requested", ());
                    return;
                }
                let _ = ui_preferences::save_window(window.app_handle());
                window.hide().unwrap();
                api.prevent_close();

                // Показываем иконку при сворачивании в трей
                let state = window.app_handle().state::<AppState>();
                let tray_opt = state.tray_handle.lock_unpoisoned().clone();
                if let Some(tray) = tray_opt {
                    let _ = tray.set_visible(true);
                }

                // Показываем уведомление (один раз за сессию)
                if !state.notification_shown.swap(true, Ordering::SeqCst) {
                    let translations = state.translations.lock_unpoisoned().clone();
                    let (title, body) = match translations.as_ref() {
                        Some(t) => (&t.minimized_title, &t.minimized_body),
                        None => (
                            &"ZAPRET UI minimized".to_string(),
                            &"It will keep running in the tray".to_string(),
                        ),
                    };

                    let _ = window
                        .app_handle()
                        .notification()
                        .builder()
                        .title(title)
                        .body(body)
                        .show();
                }

                // Cancel the native strategy test and stop its winws process.
                strategy_test::cancel(window.app_handle());
            }
        })
        .invoke_handler(tauri::generate_handler![
            elevation::get_always_run_as_admin,
            elevation::set_always_run_as_admin,
            privileges::restart_as_admin,
            privileges::elevation_context,
            privileges::request_admin_from_tray,
            tray_action,
            tray_snapshot,
            automations::get_application_rules,
            automations::save_application_rules,
            automations::choose_rule_application,
            telegram::get_telegram_config,
            telegram::save_telegram_config,
            telegram::set_telegram_autostart,
            notify_available_updates,
            take_update_open_request,
            telegram::regenerate_telegram_secret,
            telegram::update::check_telegram_update,
            telegram::update::update_telegram,
            telegram::get_telegram_status,
            telegram::install_telegram,
            telegram::start_telegram,
            telegram::restart_telegram,
            telegram::stop_telegram,
            telegram::remove_telegram,
            telegram::set_telegram_port,
            telegram::telegram_link,
            telegram::open_telegram,
            telegram::telegram_logs,
            hosts::update_hosts,
            providers::warp::get_warp_status,
            providers::warp::save_warp_sites,
            providers::warp::save_warp_applications,
            providers::warp::set_warp_protocol,
            providers::warp::set_warp_automation,
            providers::warp::diagnostics::check_warp_connection,
            providers::warp::diagnostics::create_warp_diagnostics,
            providers::warp::diagnostics::reveal_warp_diagnostics,
            providers::warp::profile::save_warp_profile,
            providers::warp::profile::reveal_warp_profile,
            providers::wiresock::get_wiresock_status,
            providers::wiresock::get_wiresock_installation,
            providers::updates::check_tunnel_updates,
            providers::wiresock::installer::install_wiresock,
            providers::wiresock::list_wiresock_profiles,
            providers::wiresock::split::get_wiresock_split_rules,
            providers::wiresock::split::global::get_wiresock_global_rules,
            providers::wiresock::split::global::save_wiresock_global_rules,
            providers::wiresock::split::global::set_wiresock_split_tunneling,
            providers::wiresock::split::save_wiresock_split_profile,
            providers::wiresock::import_wiresock_profile,
            providers::wiresock::delete_wiresock_profile,
            providers::wiresock::connect_wiresock,
            providers::wiresock::reconnect_wiresock,
            providers::wiresock::disconnect_wiresock,
            providers::wiresock::setup::get_wiresock_setup,
            providers::wiresock::setup::apply_wiresock_setup,
            providers::wiresock::setup::resume_wiresock_setup,
            providers::warp::set_warp_sites,
            providers::warp::set_warp_applications,
            providers::warp::applications::choose_warp_applications,
            providers::warp::connect_warp,
            providers::warp::disconnect_warp,
            providers::warp::get_warp_mode,
            providers::warp::set_warp_mode,
            providers::warp::set_warp_proxy_port,
            providers::warp::installer::install_warp,
            open_setup_window,
            setup_window_ready,
            finish_setup_window,
            show_app_window,
            get_tunnel_installations,
            tunnels::save_tunnel_preferences,
            fit_initial_window_height,
            get_strategies,
            remember_strategy_selection,
            import_custom_strategy,
            get_local_version_cmd,
            get_ui_version_cmd,
            get_update_proxy,
            get_zapret_status,
            start_traffic_monitor,
            stop_traffic_monitor,
            get_traffic_snapshot,
            get_filters_status,
            set_game_filter,
            set_youtube_ws,
            set_ipset_filter,
            get_fakes_info,
            set_active_fake,
            start_zapret,
            stop_zapret,
            restart_zapret,
            read_user_list,
            write_user_list,
            add_to_user_list,
            remove_from_user_list,
            save_user_list_to_file,
            ui_preferences::load_ui_preferences,
            ui_preferences::save_ui_preferences,
            ui_preferences::remember_window_geometry,
            appearance::get_windows_palette,
            appearance::load_appearance_preferences,
            appearance::save_appearance_preferences,
            appearance::export_theme_file,
            appearance::import_theme_file,
            export_backup_file,
            import_backup_file,
            update_ipset_list,
            get_remote_core_version,
            get_core_update_info,
            download_and_install_update,
            get_core_installation_state,
            rollback_core_update,
            run_diagnostics,
            clear_discord_cache,
            check_admin_privileges,
            run_tests,
            check_status_full,
            ensure_binaries_present,
            cancel_tests,
            precheck_tests,
            save_test_results,
            load_test_results,
            load_test_history,
            export_test_report,
            strategy_test::load_custom_test_targets,
            strategy_test::save_custom_test_targets,
            update_tray_translations,
            exit_app,
            check_site,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Ensure Windows receives the visibility update after its event
            // loop is ready; on a cold launch, setup-time updates can occur
            // before the notification area has finished initializing.
            if matches!(event, tauri::RunEvent::Ready) {
                let state = app.state::<AppState>();
                let tray = state.tray_handle.lock_unpoisoned().clone();
                if let Some(tray) = tray {
                    let _ = tray.set_visible(true);
                }
            }
            if matches!(event, tauri::RunEvent::Exit) {
                let _ = providers::warp::applications::shutdown();
                if let Err(error) = providers::warp::sites::shutdown() {
                    eprintln!("Failed to restore browser proxy at exit: {}", error.detail);
                }
            }
        });
}
