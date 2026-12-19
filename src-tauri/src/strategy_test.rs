use futures_util::{stream, StreamExt};
use reqwest::{header::RANGE, tls::Version, Client};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{Emitter, Manager};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::{
    core::CoreProvider, split_arguments, AppState, MutexExt, TestResult, CREATE_NO_WINDOW,
};

static TEST_RUNNING: AtomicBool = AtomicBool::new(false);
static TEST_CANCELLED: AtomicBool = AtomicBool::new(false);

pub(crate) fn is_running() -> bool {
    TEST_RUNNING.load(Ordering::Acquire)
}

const DEFAULT_TARGETS: [(&str, &str); 17] = [
    ("Discord Main", "https://discord.com"),
    ("Discord Gateway", "https://gateway.discord.gg"),
    ("Discord CDN", "https://cdn.discordapp.com"),
    ("Discord Updates", "https://updates.discord.com"),
    ("YouTube Web", "https://www.youtube.com"),
    ("YouTube Short", "https://youtu.be"),
    ("YouTube Image", "https://i.ytimg.com"),
    ("YouTube Video", "https://redirector.googlevideo.com"),
    ("Google Main", "https://www.google.com"),
    ("Google Gstatic", "https://www.gstatic.com"),
    ("Cloudflare Web", "https://www.cloudflare.com"),
    ("Cloudflare CDN", "https://cdnjs.cloudflare.com"),
    ("Cloudflare DNS 1.1.1.1", "PING:1.1.1.1"),
    ("Cloudflare DNS 1.0.0.1", "PING:1.0.0.1"),
    ("Google DNS 8.8.8.8", "PING:8.8.8.8"),
    ("Google DNS 8.8.4.4", "PING:8.8.4.4"),
    ("Quad9 DNS 9.9.9.9", "PING:9.9.9.9"),
];

#[derive(Clone)]
struct Target {
    name: String,
    url: Option<String>,
    host: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ProbeResult {
    protocol: String,
    // Any HTTP response proves the HTTP exchange completed, including 4xx/5xx.
    status_code: Option<u16>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct TargetResult {
    name: String,
    endpoint: String,
    suite: String,
    checks: Vec<ProbeResult>,
    tcp_checked: bool,
    latency_ms: Option<i32>,
}

impl TargetResult {
    fn new(target: &Target, suite: &str, tcp_checked: bool, latency_ms: Option<i32>) -> Self {
        Self {
            name: target.name.clone(),
            endpoint: target.url.clone().unwrap_or_else(|| target.host.clone()),
            suite: suite.into(),
            checks: Vec::new(),
            tcp_checked,
            latency_ms,
        }
    }

    fn counts(&self) -> (i32, i32) {
        let ok = self
            .checks
            .iter()
            .filter(|check| check.status_code.is_some())
            .count() as i32;
        (ok, self.checks.len() as i32 - ok)
    }
}

#[derive(Clone, Copy)]
enum ProbeKind {
    Http1,
    Tls12,
    Tls13,
}

impl ProbeKind {
    fn label(self) -> &'static str {
        match self {
            Self::Http1 => "HTTP/1.1",
            Self::Tls12 => "TLS 1.2",
            Self::Tls13 => "TLS 1.3",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TestKind {
    Standard,
    Dpi,
    Combined,
}

struct TestGuard;

impl TestGuard {
    fn acquire() -> Result<Self, String> {
        TEST_RUNNING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| "wizard_error_already_running".to_string())?;
        TEST_CANCELLED.store(false, Ordering::Release);
        Ok(Self)
    }
}

impl Drop for TestGuard {
    fn drop(&mut self) {
        TEST_CANCELLED.store(false, Ordering::Release);
        TEST_RUNNING.store(false, Ordering::Release);
    }
}

struct RunningStrategy<'a> {
    child: Child,
    app: &'a tauri::AppHandle,
}

struct TestIpsetOverride {
    path: PathBuf,
    original: String,
    temporary: String,
}

impl Drop for TestIpsetOverride {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl Drop for RunningStrategy<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        *self
            .app
            .state::<AppState>()
            .test_process_pid
            .lock_unpoisoned() = None;
    }
}

fn emit_progress(app: &tauri::AppHandle, message_key: &str, params: Value, kind: &str) {
    let _ = app.emit(
        "test-progress",
        json!({ "messageKey": message_key, "params": params, "kind": kind }),
    );
}

fn target_from_value(name: impl Into<String>, value: &str) -> Option<Target> {
    let name = name.into();
    if let Some(host) = value.strip_prefix("PING:") {
        let host = host.trim();
        if host.is_empty() {
            return None;
        }
        return Some(Target {
            name,
            url: None,
            host: host.to_string(),
        });
    }
    let url = reqwest::Url::parse(value).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let host = url.host_str()?.to_string();
    Some(Target {
        name,
        url: Some(url.to_string()),
        host,
    })
}

fn parse_target_line(line: &str) -> Option<Target> {
    let line = line.trim().trim_start_matches('\u{feff}');
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (name, value) = line.split_once('=')?;
    let name = name.trim();
    let value = value.trim().trim_matches('"');
    if name.is_empty() || value.is_empty() {
        return None;
    }
    target_from_value(name, value)
}

fn load_standard_targets(root: &Path) -> Vec<Target> {
    let path = root.join("utils").join("targets.txt");
    let configured = fs::read_to_string(path)
        .ok()
        .map(|content| {
            content
                .lines()
                .filter_map(parse_target_line)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !configured.is_empty() {
        return configured;
    }
    DEFAULT_TARGETS
        .iter()
        .filter_map(|(name, value)| target_from_value(*name, value))
        .collect()
}

// Keep user targets outside the managed core directory so updates and rollbacks
// cannot overwrite them. The original targets.txt remains the standard suite.
pub(crate) fn custom_targets_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("strategy_test_targets.txt"))
}

#[tauri::command]
pub(crate) fn load_custom_test_targets(app: tauri::AppHandle) -> Result<String, String> {
    match fs::read_to_string(custom_targets_path(&app)?) {
        Ok(content) => Ok(content),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn parse_custom_targets(content: &str) -> Result<Vec<Target>, String> {
    let mut targets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (index, line) in content.lines().enumerate() {
        let line = line.trim().trim_start_matches('\u{feff}').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let value = if line.contains("://") {
            line.to_string()
        } else {
            format!("https://{line}")
        };
        let invalid = || format!("invalid_target_line:{}", index + 1);
        let url = reqwest::Url::parse(&value).map_err(|_| invalid())?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || line.chars().any(char::is_whitespace)
            || line.contains('\\')
            || url.host_str().is_some_and(|host| host.contains(','))
        {
            return Err(invalid());
        }
        let mut url = url;
        url.set_fragment(None);
        if seen.insert(url.to_string()) {
            targets.push(target_from_value(line, url.as_str()).ok_or_else(invalid)?);
        }
    }
    Ok(targets)
}

pub(crate) fn validate_custom_targets(content: &str) -> Result<(), String> {
    if content.len() > 256 * 1024 { return Err("test_targets_file_large".into()); }
    parse_custom_targets(content).map(|_| ())
}
#[tauri::command]
pub(crate) fn save_custom_test_targets(
    app: tauri::AppHandle,
    content: String,
) -> Result<(), String> {
    if is_running() {
        return Err("wizard_error_already_running".into());
    }
    validate_custom_targets(&content)?;
    let path = custom_targets_path(&app)?;
    let dir = path.parent().ok_or("Missing app data directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    use std::io::Write;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    temp.write_all(content.as_bytes())
        .map_err(|e| e.to_string())?;
    temp.persist(&path).map_err(|e| e.to_string())?;
    Ok(())
}

fn append_custom_targets(targets: &mut Vec<Target>, custom: Vec<Target>) {
    let mut seen = targets
        .iter()
        .filter_map(|target| target.url.clone())
        .collect::<std::collections::HashSet<_>>();
    targets.extend(custom.into_iter().filter(|target| {
        target
            .url
            .as_ref()
            .is_some_and(|url| seen.insert(url.clone()))
    }));
}

fn build_client(kind: ProbeKind, timeout: Duration) -> Result<Client, String> {
    let mut builder = Client::builder()
        .no_proxy()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::limited(5))
        .http1_only();
    builder = match kind {
        ProbeKind::Http1 => builder,
        ProbeKind::Tls12 => builder
            .min_tls_version(Version::TLS_1_2)
            .max_tls_version(Version::TLS_1_2),
        ProbeKind::Tls13 => builder
            .min_tls_version(Version::TLS_1_3)
            .max_tls_version(Version::TLS_1_3),
    };
    builder
        .build()
        .map_err(|e| format!("Cannot build HTTP probe: {e}"))
}

async fn tcp_latency(host: &str) -> Option<i32> {
    let started = Instant::now();
    let connected = tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::TcpStream::connect((host, 443)),
    )
    .await
    .ok()?
    .ok()?;
    drop(connected);
    Some(started.elapsed().as_millis().min(i32::MAX as u128) as i32)
}

async fn standard_target(
    target: Target,
    clients: [(ProbeKind, Option<Client>); 3],
) -> TargetResult {
    let latency = tcp_latency(&target.host).await;
    let mut result = TargetResult::new(&target, "standard", true, latency);
    if let Some(url) = target.url.as_deref() {
        for (kind, client) in clients {
            let Some(client) = client else { continue };
            let status_code = client
                .get(url)
                .header(RANGE, "bytes=0-0")
                .send()
                .await
                .ok()
                .map(|response| response.status().as_u16());
            result.checks.push(ProbeResult {
                protocol: kind.label().into(),
                status_code,
            });
        }
    }
    result
}

#[derive(Deserialize)]
struct DpiSuiteEntry {
    #[serde(default)]
    id: String,
    host: String,
}

async fn load_dpi_targets() -> Vec<Target> {
    if let Ok(host) = std::env::var("MONITOR_HOST") {
        let host = host
            .trim()
            .trim_start_matches("https://")
            .trim_end_matches('/');
        if let Some(target) = target_from_value("Custom", &format!("https://{host}")) {
            return vec![target];
        }
    }
    let timeout = Duration::from_secs(5);
    if let Ok(client) = Client::builder().timeout(timeout).build() {
        if let Ok(response) = client
            .get("https://hyperion-cs.github.io/dpi-checkers/ru/tcp-16-20/suite.v2.json")
            .send()
            .await
        {
            if let Ok(entries) = response.json::<Vec<DpiSuiteEntry>>().await {
                let targets = entries
                    .into_iter()
                    .filter_map(|entry| {
                        target_from_value(
                            if entry.id.is_empty() {
                                &entry.host
                            } else {
                                &entry.id
                            },
                            &format!("https://{}", entry.host),
                        )
                    })
                    .collect::<Vec<_>>();
                if !targets.is_empty() {
                    return targets;
                }
            }
        }
    }
    [
        ("Discord", "https://discord.com"),
        ("YouTube", "https://www.youtube.com"),
        ("Google Video", "https://redirector.googlevideo.com"),
        ("Cloudflare", "https://www.cloudflare.com"),
    ]
    .into_iter()
    .filter_map(|(name, value)| target_from_value(name, value))
    .collect()
}

fn dpi_payload() -> Vec<u8> {
    let mut value = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x9e3779b97f4a7c15);
    let mut payload = vec![0u8; 64 * 1024];
    for byte in &mut payload {
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        *byte = value as u8;
    }
    payload
}

async fn dpi_target(
    target: Target,
    clients: [(ProbeKind, Option<Client>); 3],
    payload: Vec<u8>,
) -> TargetResult {
    let mut result = TargetResult::new(&target, "dpi", false, None);
    let Some(url) = target.url.as_deref() else {
        return result;
    };
    for (kind, client) in clients {
        let Some(client) = client else { continue };
        let status_code = client
            .post(url)
            .header(RANGE, "bytes=0-65535")
            .body(payload.clone())
            .send()
            .await
            .ok()
            .map(|response| response.status().as_u16());
        result.checks.push(ProbeResult {
            protocol: kind.label().into(),
            status_code,
        });
    }
    result
}

fn start_strategy<'a>(
    app: &'a tauri::AppHandle,
    executable: &Path,
    arguments: &str,
) -> Result<RunningStrategy<'a>, String> {
    let working_directory = executable
        .parent()
        .ok_or_else(|| "winws executable has no parent directory".to_string())?;
    let child = Command::new(executable)
        .args(split_arguments(arguments))
        .current_dir(working_directory)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Cannot start {}: {e}", executable.display()))?;
    *app.state::<AppState>().test_process_pid.lock_unpoisoned() = Some(child.id());
    Ok(RunningStrategy { child, app })
}

fn test_ipset_override(root: &Path) -> Result<TestIpsetOverride, String> {
    let original = root.join("lists").join("ipset-all.txt");
    let temporary = root.join("lists").join("ipset-test-any.txt");
    fs::write(&temporary, b"").map_err(|e| format!("Cannot prepare temporary DPI ipset: {e}"))?;
    Ok(TestIpsetOverride {
        path: temporary.clone(),
        original: original.to_string_lossy().into_owned(),
        temporary: temporary.to_string_lossy().into_owned(),
    })
}

pub fn cancel(app: &tauri::AppHandle) {
    TEST_CANCELLED.store(true, Ordering::Release);
    if let Some(pid) = app
        .state::<AppState>()
        .test_process_pid
        .lock_unpoisoned()
        .take()
    {
        let _ = Command::new(crate::system32_tool("taskkill.exe"))
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
}

pub async fn run(
    app: &tauri::AppHandle,
    root: &Path,
    provider: &dyn CoreProvider,
    test_type: &str,
    selected_strategy: Option<&str>,
    game_filter: &crate::core::GameFilterSettings,
) -> Result<Vec<TestResult>, String> {
    let _guard = TestGuard::acquire()?;
    let test_kind = match test_type {
        "standard" => TestKind::Standard,
        "dpi" => TestKind::Dpi,
        "combined" => TestKind::Combined,
        _ => return Err("wizard_error_invalid_test_type".to_string()),
    };
    let mut strategies = provider.strategies()?;
    if let Some(selected) = selected_strategy {
        strategies.retain(|name| name == selected);
    }
    if strategies.is_empty() {
        return Err("wizard_no_strategies".to_string());
    }

    let runs_dpi = test_kind != TestKind::Standard;
    let runs_standard = test_kind != TestKind::Dpi;
    let timeout = if runs_dpi {
        Duration::from_secs(5)
    } else {
        Duration::from_secs(4)
    };
    let clients = [ProbeKind::Http1, ProbeKind::Tls12, ProbeKind::Tls13]
        .map(|kind| (kind, build_client(kind, timeout).ok()));
    if clients.iter().all(|(_, client)| client.is_none()) {
        return Err("wizard_error_no_http_clients".to_string());
    }

    let standard_targets = if runs_standard {
        let mut targets = load_standard_targets(root);
        let custom = load_custom_test_targets(app.clone())?;
        append_custom_targets(&mut targets, parse_custom_targets(&custom)?);
        Some(targets)
    } else {
        None
    };
    let dpi_targets = if runs_dpi {
        Some(load_dpi_targets().await)
    } else {
        None
    };
    let ipset_override = runs_dpi.then(|| test_ipset_override(root)).transpose()?;
    let mut results = Vec::with_capacity(strategies.len());
    let mut best: Option<(String, i32)> = None;

    emit_progress(
        app,
        "wizard_log_starting",
        json!({ "count": strategies.len() }),
        "info",
    );

    for (index, name) in strategies.iter().enumerate() {
        if TEST_CANCELLED.load(Ordering::Acquire) {
            break;
        }
        let _ = app.emit(
            "test-config-start",
            json!({ "index": index + 1, "total": strategies.len(), "name": name }),
        );
        emit_progress(
            app,
            "wizard_log_strategy_start",
            json!({ "name": name }),
            "config",
        );

        let mut arguments = provider.parse_strategy(name, game_filter)?;
        if let Some(ipset) = ipset_override.as_ref() {
            arguments = arguments.replace(&ipset.original, &ipset.temporary);
            let user_ipset = root.join("lists").join(crate::ipset::USER_INCLUDE_FILE);
            arguments = arguments.replace(&format!(" --ipset=\"{}\"", user_ipset.display()), "");
        }
        let mut process = match start_strategy(app, &provider.winws_executable(), &arguments) {
            Ok(process) => process,
            Err(_) => {
                emit_progress(
                    app,
                    "wizard_log_strategy_failed",
                    json!({ "name": name }),
                    "error",
                );
                results.push(TestResult::failed(name.clone()));
                continue;
            }
        };
        tokio::time::sleep(Duration::from_millis(700)).await;
        if process.child.try_wait().ok().flatten().is_some() {
            emit_progress(
                app,
                "wizard_log_strategy_failed",
                json!({ "name": name }),
                "error",
            );
            results.push(TestResult::failed(name.clone()));
            continue;
        }

        let dpi_clients = clients.clone();
        let run_dpi = |targets: Vec<Target>| async move {
            let payload = dpi_payload();
            let mut probes = stream::iter(targets.clone().into_iter().map(|target| {
                let clients = dpi_clients.clone();
                let payload = payload.clone();
                async move { dpi_target(target, clients, payload).await }
            }))
            .buffer_unordered(8);
            let mut http_ok = 0;
            let mut http_error = 0;
            let mut details = Vec::new();
            while let Some(detail) = probes.next().await {
                let (ok, error) = detail.counts();
                let target = &detail.name;
                http_ok += ok;
                http_error += error;
                emit_progress(
                    app,
                    if error == 0 {
                        "wizard_log_target_ok"
                    } else {
                        "wizard_log_target_failed"
                    },
                    json!({ "target": target, "ok": ok, "total": ok + error }),
                    if error == 0 { "success" } else { "warning" },
                );
                details.push(detail);
                if TEST_CANCELLED.load(Ordering::Acquire) {
                    break;
                }
            }
            let mut result = TestResult::from_counts(name.clone(), http_ok, http_error, 0, 0, 0);
            result.targets = details;
            result
        };
        let standard_clients = clients.clone();
        let run_standard = |targets: Vec<Target>| async move {
            let mut probes = stream::iter(targets.clone().into_iter().map(|target| {
                let clients = standard_clients.clone();
                async move { standard_target(target, clients).await }
            }))
            .buffer_unordered(8);
            let (mut http_ok, mut http_error, mut ping_ok, mut ping_fail) = (0, 0, 0, 0);
            let (mut ping_sum, mut ping_count) = (0i64, 0i64);
            let mut details = Vec::new();
            while let Some(detail) = probes.next().await {
                let (ok, error) = detail.counts();
                let target = &detail.name;
                let latency = detail.latency_ms;
                http_ok += ok;
                http_error += error;
                if let Some(ms) = latency {
                    ping_ok += 1;
                    ping_sum += i64::from(ms);
                    ping_count += 1;
                } else {
                    ping_fail += 1;
                }
                let http_total = ok + error;
                let (message_key, params, kind) = if http_total == 0 {
                    match latency {
                        Some(ms) => (
                            "wizard_log_target_latency",
                            json!({ "target": target, "latency": ms }),
                            "success",
                        ),
                        None => (
                            "wizard_log_target_unreachable",
                            json!({ "target": target }),
                            "warning",
                        ),
                    }
                } else if error == 0 && latency.is_some() {
                    (
                        "wizard_log_target_ok",
                        json!({ "target": target, "ok": ok, "total": http_total }),
                        "success",
                    )
                } else {
                    (
                        "wizard_log_target_failed",
                        json!({ "target": target, "ok": ok, "total": http_total }),
                        "warning",
                    )
                };
                emit_progress(app, message_key, params, kind);
                details.push(detail);
                if TEST_CANCELLED.load(Ordering::Acquire) {
                    break;
                }
            }
            let avg = if ping_count > 0 {
                ((ping_sum + ping_count / 2) / ping_count) as i32
            } else {
                0
            };
            let mut result =
                TestResult::from_counts(name.clone(), http_ok, http_error, ping_ok, ping_fail, avg);
            result.targets = details;
            result
        };
        let mut result = match test_kind {
            TestKind::Standard => run_standard(standard_targets.clone().unwrap_or_default()).await,
            TestKind::Dpi => run_dpi(dpi_targets.clone().unwrap_or_default()).await,
            TestKind::Combined => {
                let standard = run_standard(standard_targets.clone().unwrap_or_default()).await;
                if TEST_CANCELLED.load(Ordering::Acquire) {
                    standard
                } else {
                    let dpi = run_dpi(dpi_targets.clone().unwrap_or_default()).await;
                    TestResult::from_combined(standard, dpi)
                }
            }
        };
        drop(process);
        result.incomplete = TEST_CANCELLED.load(Ordering::Acquire);
        result
            .targets
            .sort_by(|a, b| b.suite.cmp(&a.suite).then_with(|| a.name.cmp(&b.name)));

        if !result.incomplete && best.as_ref().is_none_or(|(_, score)| result.score > *score) {
            best = Some((name.clone(), result.score));
            let _ = app.emit("test-best", json!({ "config": name }));
        }
        results.push(result);
    }

    if TEST_CANCELLED.load(Ordering::Acquire) {
        emit_progress(app, "wizard_log_cancelled", json!({}), "warning");
    } else {
        emit_progress(app, "wizard_log_done", json!({}), "success");
    }
    let _ = app.emit("test-done", json!({ "count": results.len() }));
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    #[test]
    fn strategy_http_client_ignores_environment_proxy() {
        const PROXY_TEST_CHILD: &str = "ZAPRET_STRATEGY_PROXY_TEST_CHILD";
        if std::env::var_os(PROXY_TEST_CHILD).is_none() {
            // Set proxy variables in a child so parallel tests keep their own environment.
            let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let proxy_url = format!("http://{}", proxy.local_addr().unwrap());
            let output = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "strategy_test::tests::strategy_http_client_ignores_environment_proxy",
                ])
                .env(PROXY_TEST_CHILD, "1")
                .env("HTTP_PROXY", &proxy_url)
                .env("http_proxy", &proxy_url)
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        }

        tauri::async_runtime::block_on(async {
            let origin = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/", origin.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (stream, _) = origin.accept().await.unwrap();
                let mut stream = BufReader::new(stream);
                let mut line = String::new();
                loop {
                    line.clear();
                    assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                stream
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            });
            let client = build_client(ProbeKind::Http1, Duration::from_secs(2)).unwrap();
            assert_eq!(client.get(url).send().await.unwrap().status(), 204);
            server.await.unwrap();
        });
    }

    #[test]
    fn parses_configured_targets_and_rejects_unsafe_schemes() {
        let target = parse_target_line("YouTube = \"https://youtube.com/path\"").unwrap();
        assert_eq!(target.name, "YouTube");
        assert_eq!(target.host, "youtube.com");
        assert!(parse_target_line("Bad = \"http://example.com\"").is_none());
        assert!(parse_target_line("# comment").is_none());
    }

    #[test]
    fn custom_targets_accept_domains_and_https_deduplicate_and_validate() {
        let custom = parse_custom_targets(
            "# Custom sites\nexample.org\nhttps://example.org/\nhttps://example.net/path?x=1\n",
        )
        .unwrap();
        assert_eq!(custom.len(), 2);
        assert_eq!(custom[0].url.as_deref(), Some("https://example.org/"));
        assert_eq!(
            custom[1].url.as_deref(),
            Some("https://example.net/path?x=1")
        );
        assert!(parse_custom_targets("  \n# comment").unwrap().is_empty());
        for invalid in [
            "http://example.org",
            "https://user:pass@example.org",
            "bad site",
            "a.org,b.org",
        ] {
            assert_eq!(
                parse_custom_targets(&format!("example.org\n{invalid}"))
                    .err()
                    .as_deref(),
                Some("invalid_target_line:2")
            );
        }
        let mut defaults = vec![target_from_value("Existing", "https://example.org").unwrap()];
        append_custom_targets(&mut defaults, custom);
        assert_eq!(defaults.len(), 2);
        assert_eq!(defaults[0].name, "Existing");
        assert_eq!(defaults[1].host, "example.net");
    }

    #[test]
    fn reports_preserve_suite_probe_outcomes_and_legacy_results() {
        let target = target_from_value("Example", "https://example.org").unwrap();
        let mut detail = TargetResult::new(&target, "standard", true, Some(0));
        detail.checks = vec![
            ProbeResult {
                protocol: "HTTP/1.1".into(),
                status_code: Some(403),
            },
            ProbeResult {
                protocol: "TLS 1.2".into(),
                status_code: None,
            },
        ];
        assert_eq!(detail.counts(), (1, 1));
        let mut standard = TestResult::from_counts("test".into(), 1, 1, 1, 0, 0);
        standard.targets.push(detail);
        let mut dpi = TestResult::from_counts("test".into(), 1, 0, 0, 0, 0);
        dpi.targets
            .push(TargetResult::new(&target, "dpi", false, None));
        let result = TestResult::from_combined(standard, dpi);
        let encoded = serde_json::to_string(&result).unwrap();
        let decoded: TestResult = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.targets.len(), 2);
        assert_eq!(decoded.targets[0].checks[0].status_code, Some(403));
        assert_eq!(decoded.targets[0].latency_ms, Some(0));
        assert_eq!(decoded.targets[1].suite, "dpi");
        let old: TestResult = serde_json::from_value(json!({
            "config": "old", "status": "success", "http_ok": 3, "http_error": 0,
            "ping_ok": 1, "ping_fail": 0
        }))
        .unwrap();
        assert!(old.targets.is_empty());
        assert!(!old.incomplete);
    }

    #[test]
    fn creates_incompressible_sized_dpi_payload() {
        let payload = dpi_payload();
        assert_eq!(payload.len(), 65_536);
        assert!(payload.windows(2).any(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn combined_score_weights_each_suite_independently() {
        let standard = TestResult::from_counts("test".into(), 3, 0, 2, 0, 15);
        let dpi = TestResult::from_counts("test".into(), 12, 0, 0, 0, 0);

        let result = TestResult::from_combined(standard, dpi);

        assert_eq!(result.score, 1_000);
        assert_eq!(result.avg_ping_ms, 15);
    }
}
