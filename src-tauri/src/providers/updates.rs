use super::{file_version, warp, wiresock};
use crate::core::{compare_versions, CoreUpdateStatus};
use serde::Serialize;
use std::time::Duration;

const WARP_RELEASES: &str = "https://developers.cloudflare.com/cloudflare-one/team-and-resources/devices/cloudflare-one-client/download/index.md";
const WIRESOCK_RELEASES: &str =
    "https://wiresock.net/wiresock-secure-connect/download-wiresock-vpn-client/";
const MAX_RELEASE_PAGE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize)]
struct TunnelUpdate {
    current: Option<String>,
    latest: Option<String>,
    available: bool,
    status: Option<CoreUpdateStatus>,
    pro: bool,
}

#[derive(Serialize)]
pub(crate) struct TunnelUpdates {
    warp: Option<TunnelUpdate>,
    wiresock: Option<TunnelUpdate>,
}

fn release_version(value: &str) -> Option<&str> {
    let mut parts = value.split('.');
    (parts.clone().count() == 4
        && parts.all(|part| {
            part.bytes().all(|byte| byte.is_ascii_digit()) && part.parse::<u32>().is_ok()
        }))
    .then_some(value)
}

fn latest_warp(page: &str) -> Option<&str> {
    let mut windows = page
        .lines()
        .skip_while(|line| line.trim() != "## Windows")
        .skip(1)
        .take_while(|line| line.trim() != "## macOS");
    let (_, release) = windows.find_map(|line| {
        line.split_once("https://downloads.cloudflareclient.com/v1/download/windows/version/")
    })?;
    release_version(release.split(['"', ')']).next()?)
}

fn latest_wiresock(page: &str) -> Option<&str> {
    // The public download page lists the stable builds before the beta section.
    let stable = page.split("Beta release:").next()?;
    stable
        .split("/_api/download-release.php?")
        .skip(1)
        .find_map(|link| {
            let query = link
                .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<'))
                .next()?;
            let mut product = None;
            let mut version = None;
            for pair in query.split('&') {
                // HTML may encode the ampersand as &amp; or as a numeric entity.
                let pair = pair.rsplit(';').next().unwrap_or(pair);
                match pair.split_once('=') {
                    Some(("product", value)) => product = Some(value),
                    Some(("version", value)) => version = Some(value),
                    _ => {}
                }
            }
            if product == Some("wiresock-secure-connect") {
                return release_version(version?);
            }
            None
        })
}

async fn load_release_page(url: &str) -> Option<String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .user_agent("zapret-ui-updater")
        .build()
        .ok()?;
    let mut response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > MAX_RELEASE_PAGE_BYTES - body.len() {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    String::from_utf8(body).ok()
}

async fn check(
    current: Option<String>,
    url: &str,
    parse: fn(&str) -> Option<&str>,
    pro: bool,
    enabled: bool,
) -> TunnelUpdate {
    let latest = if enabled {
        load_release_page(url)
            .await
            .and_then(|page| parse(&page).map(str::to_owned))
    } else {
        None
    };
    let status = enabled.then(|| match (&current, &latest) {
        (Some(current), Some(latest)) => compare_versions(current, latest),
        _ => CoreUpdateStatus::Unknown,
    });
    TunnelUpdate {
        current,
        latest,
        available: status == Some(CoreUpdateStatus::UpdateAvailable),
        status,
        pro,
    }
}

#[tauri::command]
pub(crate) async fn check_tunnel_updates(check_warp: bool, check_wiresock: bool) -> TunnelUpdates {
    let warp = async {
        let cli = warp::discover()?;
        // The CLI's numeric file version may omit the release's build number.
        let current = file_version(&cli.with_file_name("Cloudflare WARP.exe"));
        Some(check(current, WARP_RELEASES, latest_warp, false, check_warp).await)
    };
    let wiresock = async {
        let installation = wiresock::get_wiresock_installation();
        if !installation.installed {
            return None;
        }
        Some(
            check(
                installation.version,
                WIRESOCK_RELEASES,
                latest_wiresock,
                installation.pro,
                check_wiresock,
            )
            .await,
        )
    };
    let (warp, wiresock) = futures_util::future::join(warp, wiresock).await;
    TunnelUpdates { warp, wiresock }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_windows_stable_release_before_history() {
        let page = r#"
## Windows
[Download latest stable release](https://downloads.cloudflareclient.com/v1/download/windows/ga)
<a href="https://downloads.cloudflareclient.com/v1/download/windows/version/2026.9.4083.0">Download</a>
<a href="https://downloads.cloudflareclient.com/v1/download/windows/version/2026.9.3927.0">Download</a>
## macOS
<a href="https://downloads.cloudflareclient.com/v1/download/macos/version/2027.1.1.0">Download</a>
"#;
        assert_eq!(latest_warp(page), Some("2026.9.4083.0"));
        assert_eq!(
            latest_warp(page.split("## macOS").next().unwrap().trim_start()),
            Some("2026.9.4083.0")
        );
        assert_eq!(latest_warp("## macOS\nhttps://downloads.cloudflareclient.com/v1/download/macos/version/2027.1.1.0"), None);
    }

    #[test]
    fn reads_wiresock_stable_release_before_beta_and_validates_number() {
        let page = r#"
<a href="/_api/download-release.php?platform=windows_x64&amp;product=wiresock-secure-connect&#038;version=3.8.2.1">Download</a>
<p>Beta release: 3.9.5.1</p>
<a href="/_api/download-release.php?product=wiresock-secure-connect&version=3.9.5.1">Download</a>
"#;
        assert_eq!(latest_wiresock(page), Some("3.8.2.1"));
        assert_eq!(latest_wiresock(page.split_once("<p>").unwrap().1), None);
        assert_eq!(release_version("3.8.2.1.4"), None);
        assert_eq!(release_version("3.8.2.beta"), None);
    }
}
