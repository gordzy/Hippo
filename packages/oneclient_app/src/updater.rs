use std::cell::Cell;

use cargo_packager_updater::Update;
use oneclient_cli::update::{can_self_update, check_for_update};
use oneclient_events::{Choice, EventBus, Prompt};
use uuid::Uuid;

use crate::constants::RELEASES_URL;
use crate::i18n::{t, tf};

pub const UPDATE_CHOICE_INSTALL: &str = "update.install";

enum UpdateAnswer {
    Install,
}

fn update_prompt(version: &str) -> Prompt<UpdateAnswer> {
    Prompt::new(
        t("oneclient.updater.available.title"),
        tf("oneclient.updater.prompt.body", &[&version]),
    )
    .option(
        Choice::primary(UPDATE_CHOICE_INSTALL, t("oneclient.updater.prompt.install")),
        UpdateAnswer::Install,
    )
    .dismiss(t("oneclient.updater.prompt.not_now"))
}

const PROGRESS_STEP: u64 = 256 * 1024;

pub fn spawn_update_check(auto_install: bool, events: EventBus) {
    tokio::spawn(async move {
        if let Err(err) = run_check(auto_install, events).await {
            tracing::warn!("update check failed: {err:#}");
        }
    });
}

/// Debug-only drives the full auto-update UX
pub fn spawn_simulated_update() {
    tokio::spawn(async move {
        if let Err(err) = run_simulated_update().await {
            tracing::warn!("simulated update failed: {err:#}");
        }
    });
}

async fn run_simulated_update() -> anyhow::Result<()> {
    const FAKE_VERSION: &str = "9999.9999.9999";
    const FAKE_TOTAL: u64 = 48 * 1024 * 1024;

    let events = crate::launcher::state()?.services.events.clone();

    if events.ask(update_prompt(FAKE_VERSION)).await?.is_none() {
        tracing::info!("user declined simulated update");
        return Ok(());
    }

    let progress_id = Uuid::new_v4();
    let label = tf("oneclient.updater.downloading", &[&FAKE_VERSION]);

    let mut downloaded = 0u64;
    events.progress(progress_id, &label, downloaded, FAKE_TOTAL);
    while downloaded < FAKE_TOTAL {
        downloaded = (downloaded + PROGRESS_STEP * 8).min(FAKE_TOTAL);
        events.progress(progress_id, &label, downloaded, FAKE_TOTAL);
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    events.finish_progress(
        progress_id,
        t("oneclient.updater.finished.title"),
        tf("oneclient.updater.finished.body", &[&FAKE_VERSION]),
    );

    Ok(())
}

// ---- Hippo's own update feed ----
// The Windows build publishes each installer and a small latest.json to Hippo's server.
// The launcher checks it at start and every few hours, asks before installing, checks the
// download's SHA-256, then runs the installer unattended; the installer restarts Hippo.

const HIPPO_UPDATE_SERVER: &str = "https://hippo.gordzyy.workers.dev/update";
const HIPPO_RECHECK: std::time::Duration = std::time::Duration::from_secs(4 * 60 * 60);
static HIPPO_OFFERED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static HIPPO_LOOP: std::sync::Once = std::sync::Once::new();

#[derive(serde::Deserialize, Clone)]
struct HippoRelease {
    version: String,
    file: String,
    sha256: String,
    size: u64,
    #[serde(default)]
    notes: String,
}

fn hippo_is_newer(latest: &str, current: &str) -> bool {
    let parse = |v: &str| cargo_packager_updater::semver::Version::parse(v.trim_start_matches('v')).ok();
    match (parse(latest), parse(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn hippo_http() -> anyhow::Result<reqwest::Client> {
    Ok(crate::launcher::state()?.services.requester.http().clone())
}

/// Returns true when Hippo's feed handled the check (offered, installed or declined)
async fn hippo_check(events: &EventBus) -> anyhow::Result<bool> {
    let response = hippo_http()?
        .get(format!("{HIPPO_UPDATE_SERVER}/latest.json"))
        .send()
        .await?;
    if !response.status().is_success() {
        tracing::info!(status = %response.status(), "no Hippo update published");
        return Ok(false);
    }
    let release: HippoRelease = response.json().await?;
    if !hippo_is_newer(&release.version, env!("CARGO_PKG_VERSION")) {
        tracing::info!(latest = %release.version, "Hippo Client is up to date");
        return Ok(true);
    }
    {
        let mut offered = HIPPO_OFFERED.lock().unwrap_or_else(|e| e.into_inner());
        if offered.as_deref() == Some(release.version.as_str()) {
            return Ok(true);
        }
        *offered = Some(release.version.clone());
    }
    tracing::info!(version = %release.version, "Hippo update available");

    let mut prompt = update_prompt(&release.version);
    if !release.notes.trim().is_empty() {
        prompt = Prompt::new(
            t("oneclient.updater.available.title"),
            format!("{}\n\n{}", tf("oneclient.updater.prompt.body", &[&release.version]), release.notes.trim()),
        )
        .option(
            Choice::primary(UPDATE_CHOICE_INSTALL, t("oneclient.updater.prompt.install")),
            UpdateAnswer::Install,
        )
        .dismiss(t("oneclient.updater.prompt.not_now"));
    }
    // Always asks: Hippo never installs an update without the click
    if events.ask(prompt).await?.is_none() {
        tracing::info!("user declined Hippo update {}", release.version);
        return Ok(true);
    }
    hippo_download_and_install(release, events.clone()).await?;
    Ok(true)
}

async fn hippo_download_and_install(release: HippoRelease, events: EventBus) -> anyhow::Result<()> {
    use futures_util::StreamExt;
    use sha2::Digest;

    let progress_id = Uuid::new_v4();
    let label = tf("oneclient.updater.downloading", &[&release.version]);
    events.progress(progress_id, &label, 0, release.size);

    let result: anyhow::Result<Vec<u8>> = async {
        let response = hippo_http()?
            .get(format!("{HIPPO_UPDATE_SERVER}/{}", release.file))
            .send()
            .await?
            .error_for_status()?;
        let mut bytes = Vec::with_capacity(release.size as usize);
        let mut last_sent = 0u64;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            bytes.extend_from_slice(&chunk?);
            let now = bytes.len() as u64;
            if now - last_sent >= PROGRESS_STEP || now >= release.size {
                last_sent = now;
                events.progress(progress_id, &label, now, release.size);
            }
        }
        let digest = sha2::Sha256::digest(&bytes);
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        anyhow::ensure!(hex == release.sha256, "the download didn't match its checksum");
        Ok(bytes)
    }
    .await;

    let bytes = match result {
        Ok(bytes) => bytes,
        Err(err) => {
            events.fail_progress(progress_id, t("oneclient.updater.failed.title"), err.to_string());
            return Err(err);
        }
    };
    events.finish_progress(
        progress_id,
        t("oneclient.updater.finished.title"),
        tf("oneclient.updater.finished.body", &[&release.version]),
    );
    hippo_run_installer(bytes)
}

#[cfg(windows)]
fn hippo_run_installer(bytes: Vec<u8>) -> anyhow::Result<()> {
    let temp = std::env::temp_dir();
    remove_leftover_installers(&temp);
    let installer = temp.join(format!("{INSTALLER_PREFIX}{}.exe", Uuid::new_v4()));
    // /P: passive (progress bar, no questions), /R: start Hippo again afterwards, /NS: no new shortcuts
    let args = ["/P".to_string(), "/R".to_string(), "/NS".to_string()];
    let started = std::fs::write(&installer, &bytes)
        .map_err(anyhow::Error::from)
        .and_then(|()| shell_execute(&installer, &command_line(&args)));
    if let Err(err) = started {
        let _ = std::fs::remove_file(&installer);
        return Err(err.context("installer failed to start"));
    }
    oneclient_cli::ipc::send(oneclient_cli::ipc::IpcCommand::Quit);
    Ok(())
}

#[cfg(not(windows))]
fn hippo_run_installer(_bytes: Vec<u8>) -> anyhow::Result<()> {
    anyhow::bail!("automatic updates are only available on Windows")
}

fn spawn_hippo_recheck(events: EventBus) {
    HIPPO_LOOP.call_once(|| {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(HIPPO_RECHECK).await;
                if let Err(err) = hippo_check(&events).await {
                    tracing::warn!("Hippo update check failed: {err:#}");
                }
            }
        });
    });
}

async fn run_check(auto_install: bool, events: EventBus) -> anyhow::Result<()> {
    spawn_hippo_recheck(events.clone());
    match hippo_check(&events).await {
        Ok(true) => return Ok(()),
        Ok(false) => {}
        Err(err) => tracing::warn!("Hippo update check failed: {err:#}"),
    }
    // `check_update` performs a blocking HTTP request so offload it to a thread pool
    let Some(update) = tokio::task::spawn_blocking(check_for_update).await?? else {
        tracing::info!("no update available");
        return Ok(());
    };

    tracing::info!("update available: {}", update.version);

    // cargo-packager-updater can only replace an AppImage in place deb/rpm installs live
    // under a package-managed path that an install would fail on or clobber
    if !can_self_update() {
        tracing::info!("install is not self-updatable (non-AppImage Linux); notifying only");
        notify_manual_update(&events, &update.version);
        return Ok(());
    }

    if !auto_install && events.ask(update_prompt(&update.version)).await?.is_none() {
        tracing::info!("user declined update {}", update.version);
        return Ok(());
    }

    download_and_install(update, events).await
}

fn notify_manual_update(events: &EventBus, version: &str) {
    events
        .notify(t("oneclient.updater.available.title"))
        .body(tf(
            "oneclient.updater.manual.body",
            &[&version, &RELEASES_URL],
        ))
        .link(RELEASES_URL)
        .send();
}

/// Debug-only shows the notify-only toast that non-self-updatable installs get
pub fn simulate_manual_update_toast() {
    match crate::launcher::state() {
        Ok(state) => notify_manual_update(&state.services.events, "9999.9999.9999"),
        Err(err) => tracing::warn!("simulated update toast failed: {err:#}"),
    }
}

async fn download_and_install(update: Update, events: EventBus) -> anyhow::Result<()> {
    let progress_id = Uuid::new_v4();
    let version = update.version.clone();
    let label = tf("oneclient.updater.downloading", &[&version]);

    events.progress(progress_id, &label, 0, 0);

    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let downloaded = Cell::new(0u64);
        let last_sent = Cell::new(0u64);

        let bytes = update.download_extended(
            |chunk, total| {
                let now = downloaded.get() + chunk as u64;
                downloaded.set(now);
                let total = total.unwrap_or(0);

                if now == chunk as u64
                    || (total > 0 && now >= total)
                    || now - last_sent.get() >= PROGRESS_STEP
                {
                    last_sent.set(now);
                    events.progress(progress_id, &label, now, total);
                }
            },
            || {},
        )?;

        let total = downloaded.get().max(1);
        events.progress(progress_id, &label, total, total);

        if let Err(err) = install(&update, bytes) {
            events.fail_progress(
                progress_id,
                t("oneclient.updater.failed.title"),
                tf("oneclient.updater.manual.body", &[&version, &RELEASES_URL]),
            );
            return Err(err);
        }

        // Converts the same download card into its finished state rather than adding a second
        events.finish_progress(
            progress_id,
            t("oneclient.updater.finished.title"),
            tf("oneclient.updater.finished.body", &[&version]),
        );
        Ok(())
    })
    .await??;

    tracing::info!("update installed; restart to apply");
    Ok(())
}

#[cfg(windows)]
fn install(update: &Update, bytes: Vec<u8>) -> anyhow::Result<()> {
    use cargo_packager_updater::UpdateFormat;

    if !matches!(update.format, UpdateFormat::Nsis) {
        return Ok(update.install(bytes)?);
    }

    let temp = std::env::temp_dir();
    remove_leftover_installers(&temp);

    let installer = temp.join(format!("{INSTALLER_PREFIX}{}.exe", Uuid::new_v4()));
    let started = std::fs::write(&installer, &bytes)
        .map_err(anyhow::Error::from)
        .and_then(|()| shell_execute(&installer, &command_line(&installer_args(update))));
    if let Err(err) = started {
        let _ = std::fs::remove_file(&installer);
        return Err(err.context("installer failed to start"));
    }

    oneclient_cli::ipc::send(oneclient_cli::ipc::IpcCommand::Quit);
    Ok(())
}

#[cfg(windows)]
const INSTALLER_PREFIX: &str = "oneclient-update-";

#[cfg(windows)]
fn remove_leftover_installers(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with(INSTALLER_PREFIX) && name.ends_with(".exe") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(windows)]
fn installer_args(update: &Update) -> Vec<String> {
    let win_config = update.config.windows.clone().unwrap_or_default();
    win_config
        .install_mode
        .unwrap_or_default()
        .nsis_args()
        .iter()
        .map(|arg| (*arg).to_string())
        .chain(win_config.installer_args.unwrap_or_default())
        .collect()
}

#[cfg(windows)]
fn command_line(args: &[String]) -> String {
    let quote = |arg: &String| {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.clone();
        }
        let mut quoted = String::from('"');
        let mut slashes = 0;
        for c in arg.chars() {
            if c == '\\' {
                slashes += 1;
                continue;
            }
            let escapes = if c == '"' { slashes * 2 + 1 } else { slashes };
            quoted.extend(std::iter::repeat_n('\\', escapes));
            quoted.push(c);
            slashes = 0;
        }
        quoted.extend(std::iter::repeat_n('\\', slashes * 2));
        quoted.push('"');
        quoted
    };
    args.iter().map(quote).collect::<Vec<_>>().join(" ")
}

#[cfg(windows)]
fn shell_execute(file: &std::path::Path, parameters: &str) -> anyhow::Result<()> {
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};

    let file = HSTRING::from(file);
    let parameters = HSTRING::from(parameters);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut info) }?;
    Ok(())
}

#[cfg(not(windows))]
fn install(update: &Update, bytes: Vec<u8>) -> anyhow::Result<()> {
    Ok(update.install(bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hippo_versions_compare_numerically() {
        assert!(hippo_is_newer("1.0.12", "1.0.11"));
        assert!(hippo_is_newer("1.0.10", "1.0.9"));
        assert!(!hippo_is_newer("1.0.11", "1.0.11"));
        assert!(!hippo_is_newer("1.0.9", "1.0.10"));
        assert!(!hippo_is_newer("garbage", "1.0.10"));
    }

    #[cfg(windows)]
    #[test]
    fn installer_arguments_survive_windows_command_line_parsing() {
        let args: Vec<String> = ["/P", "", "a b", r#"say "hi""#, r"C:\my dir\", r#"x\"y"#]
            .map(String::from)
            .to_vec();
        assert_eq!(
            command_line(&args),
            r#"/P "" "a b" "say \"hi\"" "C:\my dir\\" "x\\\"y""#
        );
    }

    #[cfg(windows)]
    #[test]
    fn leftover_installers_are_removed_and_other_files_kept() {
        let dir = std::env::temp_dir().join(format!("oneclient-updater-test-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let leftover = dir.join(format!("{INSTALLER_PREFIX}old.exe"));
        let unrelated = dir.join("other.exe");
        std::fs::write(&leftover, b"").unwrap();
        std::fs::write(&unrelated, b"").unwrap();

        remove_leftover_installers(&dir);

        assert!(!leftover.exists());
        assert!(unrelated.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
