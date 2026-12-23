#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(serde::Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(serde::Deserialize, Clone)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    size: Option<u64>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct InstalledState {
    tag: String,
}

#[derive(Clone, Default)]
struct ProgressState {
    message: String,
    percent: u32,
    done: bool,
    error: Option<String>,
}

fn main() {
    if let Err(err) = run() {
        show_error(&format!("Integrity Launcher failed to start:\n{err:#}"));
    }
}

fn run() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().unwrap_or_else(|| Path::new("."));
    let app_dir = base.join("app");
    std::fs::create_dir_all(&app_dir)?;
    let app_exe = app_dir.join("integrity_launcher.exe");
    let state_path = app_dir.join("update-state.json");

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;

    let progress = Arc::new(Mutex::new(ProgressState {
        message: "Checking for updates...".to_string(),
        percent: 0,
        done: false,
        error: None,
    }));

    let p2 = progress.clone();
    let app_exe2 = app_exe.clone();
    let state_path2 = state_path.clone();
    let handle = std::thread::spawn(move || {
        let result = runtime.block_on(check_and_update(&app_exe2, &state_path2, p2.clone()));
        let mut p = p2.lock().unwrap();
        match result {
            Ok(UpdateOutcome::UpToDate) => {
                p.message = "Integrity Launcher is up to date.".to_string();
                p.percent = 100;
                p.done = true;
            }
            Ok(UpdateOutcome::Updated(tag)) => {
                p.message = format!("Updated to {tag}.");
                p.percent = 100;
                p.done = true;
            }
            Ok(UpdateOutcome::Offline(msg)) => {
                p.error = Some(format!("Cannot check update because you don't have internet connection.\n\n{msg}"));
                p.done = true;
            }
            Err(err) => {
                if app_exe2.exists() {
                    p.error = Some(format!("Update check failed, launching local version.\n\n{err:#}"));
                    p.done = true;
                } else {
                    p.error = Some(format!("{err:#}"));
                    p.done = true;
                }
            }
        }
    });

    // Minimal progress UI: on Windows we could show a window, but to keep this portable-safe
    // we use a simple timed wait with console output and then dialogs for outcomes.
    // (Progress percent is tracked for future native UI wiring.)
    while !progress.lock().unwrap().done {
        let (msg, pct) = {
            let p = progress.lock().unwrap();
            (p.message.clone(), p.percent)
        };
        eprintln!("[{pct:>3}%] {msg}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let _ = handle.join();

    let (err, msg) = {
        let p = progress.lock().unwrap();
        (p.error.clone(), p.message.clone())
    };

    if let Some(err) = err {
        if err.starts_with("Cannot check update because you don't have internet connection") {
            show_warning(&err);
        } else if app_exe.exists() {
            show_warning(&err);
        } else {
            anyhow::bail!(err);
        }
    } else {
        let _ = msg;
    }

    launch_app(&app_exe)?;
    Ok(())
}

enum UpdateOutcome {
    UpToDate,
    Updated(String),
    Offline(String),
}

async fn check_and_update(
    app_exe: &Path,
    state_path: &Path,
    progress: Arc<Mutex<ProgressState>>,
) -> anyhow::Result<UpdateOutcome> {
    set_progress(&progress, "Checking latest release on GitHub...", 5);

    let client = reqwest::Client::builder()
        .user_agent("IntegrityLauncher-Bootstrapper")
        .build()?;

    let release = match client
        .get("https://api.github.com/repos/kevanrafa/Integrity-Launcher/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(resp) => resp.error_for_status()?.json::<GithubRelease>().await?,
        Err(err) => {
            if err.is_connect() || err.is_timeout() || err.is_request() {
                if app_exe.exists() {
                    return Ok(UpdateOutcome::Offline(err.to_string()));
                }
            }
            return Err(err.into());
        }
    };

    let installed: InstalledState = std::fs::read(state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();

    if installed.tag == release.tag_name && app_exe.exists() {
        set_progress(&progress, "Already up to date.", 100);
        return Ok(UpdateOutcome::UpToDate);
    }

    let asset = select_windows_asset(&release.assets)
        .ok_or_else(|| anyhow::anyhow!("No Windows app asset found in latest release"))?;

    set_progress(&progress, &format!("Downloading update {}...", release.tag_name), 10);
    let mut resp = client
        .get(&asset.browser_download_url)
        .send()
        .await?
        .error_for_status()?;

    let total = resp
        .content_length()
        .or(asset.size)
        .unwrap_or(0);

    let mut downloaded: u64 = 0;
    let mut bytes: Vec<u8> = Vec::with_capacity(total as usize);
    while let Some(chunk) = resp.chunk().await? {
        downloaded += chunk.len() as u64;
        bytes.extend_from_slice(&chunk);
        let pct = if total > 0 {
            10 + ((downloaded * 85) / total) as u32
        } else {
            50
        };
        set_progress(&progress, &format!("Downloading update {}... ({} KB)", release.tag_name, downloaded / 1024), pct.min(95));
    }

    set_progress(&progress, "Installing update...", 97);
    let tmp = app_exe.with_extension("exe.download");
    std::fs::write(&tmp, &bytes)?;
    // Bootstrapper is a different executable than the app, so replacement is safe.
    if app_exe.exists() {
        let _ = std::fs::remove_file(app_exe);
    }
    std::fs::rename(&tmp, app_exe)?;

    let state = InstalledState { tag: release.tag_name.clone() };
    std::fs::write(state_path, serde_json::to_vec_pretty(&state)?)?;

    set_progress(&progress, "Update installed.", 100);
    Ok(UpdateOutcome::Updated(release.tag_name))
}

fn set_progress(progress: &Arc<Mutex<ProgressState>>, message: &str, percent: u32) {
    let mut p = progress.lock().unwrap();
    p.message = message.to_string();
    p.percent = percent;
}

fn select_windows_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    let mut best: Option<(i32, &GithubAsset)> = None;
    for asset in assets {
        let name = asset.name.to_lowercase();
        let mut score = 0;
        let is_windows = name.contains("windows") || name.ends_with(".exe");
        if !is_windows {
            continue;
        }
        score += 10;
        if name.contains("integrity") { score += 5; }
        if name.contains("launcher") { score += 2; }
        if name.ends_with(".exe") { score += 3; }
        if name.contains("setup") || name.contains("installer") || name.contains("bootstrapper") {
            score -= 10;
        }
        if best.map(|(b, _)| score > b).unwrap_or(true) {
            best = Some((score, asset));
        }
    }
    best.map(|(_, a)| a)
}

fn launch_app(app_exe: &Path) -> anyhow::Result<()> {
    if !app_exe.exists() {
        anyhow::bail!("App not found: {}", app_exe.display());
    }
    let mut cmd = std::process::Command::new(app_exe);
    cmd.current_dir(app_exe.parent().unwrap_or(Path::new(".")));
    cmd.spawn()?;
    Ok(())
}

fn show_error(msg: &str) {
    eprintln!("{msg}");
    let _ = native_dialog::DialogBuilder::message()
        .set_level(native_dialog::MessageLevel::Error)
        .set_title("Integrity Launcher")
        .set_text(msg.to_string())
        .alert()
        .show();
}

fn show_warning(msg: &str) {
    eprintln!("{msg}");
    let _ = native_dialog::DialogBuilder::message()
        .set_level(native_dialog::MessageLevel::Warning)
        .set_title("Integrity Launcher")
        .set_text(msg.to_string())
        .alert()
        .show();
}
