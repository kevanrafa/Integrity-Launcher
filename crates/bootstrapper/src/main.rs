use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;



const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/kevanrafa/Integrity-Launcher/releases/latest";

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    skip_tag: Option<String>,
}

#[derive(Clone, Default)]
struct ProgressState {
    message: String,
    percent: u32,
    done: bool,
    error: Option<String>,
    skip_warning: bool,
}

fn main() {
    print_banner();
    if let Err(err) = run() {
        show_error(&format!("Integrity Launcher failed to start:\n{err:#}"));
    }
}

fn print_banner() {
    println!();
    println!("  ╔══════════════════════════════════════════════╗");
    println!("  ║      INTEGRITY LAUNCHER // UPDATER           ║");
    println!("  ║      secure channel: github.com/kevanrafa     ║");
    println!("  ╚══════════════════════════════════════════════╝");
    println!();
}

fn run() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().unwrap_or_else(|| Path::new("."));
    let app_dir = base.join("app");
    std::fs::create_dir_all(&app_dir)?;
    let app_exe = app_dir.join("integrity_launcher.exe");
    let state_path = app_dir.join("update-state.json");
    let lock_path = app_dir.join("update.lock");

    // Prevent concurrent bootstrapper instances from racing on download/replace.
    let update_lock = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(&lock_path)
    {
        Ok(file) => match file.try_lock() {
            Ok(()) => Some(file),
            Err(_) => {
                if app_exe.exists() {
                    return launch_app(&app_exe);
                }
                anyhow::bail!("Another Integrity Launcher update is already in progress.");
            }
        },
        Err(_) => None,
    };

    // If the launcher binary is already running/locked, skip self-update and focus it.
    if app_exe.exists() && is_file_locked(&app_exe) {
        drop(update_lock);
        return launch_app(&app_exe);
    }

    let progress = Arc::new(Mutex::new(ProgressState {
        message: "Booting updater core...".to_string(),
        percent: 2,
        done: false,
        error: None,
        skip_warning: false,
    }));

    let p2 = progress.clone();
    let app_exe2 = app_exe.clone();
    let state_path2 = state_path.clone();
    let handle = std::thread::spawn(move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(err) => {
                let mut p = p2.lock().unwrap();
                p.error = Some(format!("Failed to initialize updater runtime:\n{err:#}"));
                p.done = true;
                return;
            }
        };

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
            Ok(UpdateOutcome::Busy) => {
                p.skip_warning = true;
                p.percent = 100;
                p.done = true;
            }
            Ok(UpdateOutcome::Offline(msg)) => {
                p.error = Some(format!(
                    "Cannot check update because you don't have internet connection.\n\n{msg}"
                ));
                p.done = true;
            }
            Err(err) => {
                if app_exe2.exists() {
                    p.error = Some(format!(
                        "Update check failed, launching local version.\n\n{err:#}"
                    ));
                    p.done = true;
                } else {
                    p.error = Some(format!("{err:#}"));
                    p.done = true;
                }
            }
        }
    });

    let mut last_msg = String::new();
    let mut last_pct = u32::MAX;
    loop {
        let (done, msg, pct) = {
            let p = progress.lock().unwrap();
            (p.done, p.message.clone(), p.percent)
        };
        if msg != last_msg || pct != last_pct {
            print_progress(pct, &msg);
            last_msg = msg;
            last_pct = pct;
        }
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = handle.join();
    drop(update_lock);

    let (err, skip_warning) = {
        let p = progress.lock().unwrap();
        (p.error.clone(), p.skip_warning)
    };

    if !skip_warning {
        if let Some(err) = err {
            if app_exe.exists() {
                show_warning(&err);
            } else {
                anyhow::bail!(err);
            }
        }
    }

    launch_app(&app_exe)?;
    Ok(())
}

enum UpdateOutcome {
    UpToDate,
    Updated(String),
    Offline(String),
    Busy,
}

async fn check_and_update(
    app_exe: &Path,
    state_path: &Path,
    progress: Arc<Mutex<ProgressState>>,
) -> anyhow::Result<UpdateOutcome> {
    set_progress(&progress, "Connecting to GitHub: kevanrafa/Integrity-Launcher...", 8);
    set_progress(&progress, "Checking latest release on GitHub...", 15);

    let client = reqwest::Client::builder()
        .user_agent("IntegrityLauncher-Bootstrapper")
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(20))
        .build()?;

    let release = match client
        .get(RELEASES_LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(resp) => resp.error_for_status()?.json::<GithubRelease>().await?,
        Err(err) => {
            if (err.is_connect() || err.is_timeout() || err.is_request()) && app_exe.exists() {
                return Ok(UpdateOutcome::Offline(err.to_string()));
            }
            return Err(err.into());
        }
    };

    let installed: InstalledState = std::fs::read(state_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();

    if app_exe.exists()
        && (installed.tag == release.tag_name
            || installed.skip_tag.as_deref() == Some(release.tag_name.as_str()))
    {
        set_progress(&progress, &format!("Local build is up to date ({}). Launching...", release.tag_name), 100);
        return Ok(UpdateOutcome::UpToDate);
    }

    if app_exe.exists() && is_file_locked(app_exe) {
        return Ok(UpdateOutcome::Busy);
    }

    let asset = select_windows_asset(&release.assets)
        .ok_or_else(|| anyhow::anyhow!("No Windows app asset found in latest release"))?;

    set_progress(
        &progress,
        &format!("New version found: {}. Starting download...", release.tag_name),
        10,
    );

    let mut resp = client
        .get(&asset.browser_download_url)
        .send()
        .await?
        .error_for_status()?;

    let total = resp.content_length().or(asset.size).unwrap_or(0);
    let tmp = app_exe.with_extension("exe.download");
    let backup = app_exe.with_extension("exe.old");
    let _ = std::fs::remove_file(&tmp);

    let download_result: anyhow::Result<u64> = async {
        let mut file = File::create(&tmp)?;
        let mut downloaded: u64 = 0;
        let mut header = [0u8; 2];
        let mut header_len: usize = 0;

        while let Some(chunk) = resp.chunk().await? {
            if header_len < 2 {
                let take = (2 - header_len).min(chunk.len());
                header[header_len..header_len + take].copy_from_slice(&chunk[..take]);
                header_len += take;
            }
            file.write_all(&chunk)?;
            downloaded += chunk.len() as u64;

            let pct = if total > 0 {
                10 + ((downloaded.saturating_mul(85)) / total) as u32
            } else {
                50
            };
            let downloaded_mb = downloaded as f64 / (1024.0 * 1024.0);
            let total_mb = total as f64 / (1024.0 * 1024.0);
            let msg = if total > 0 {
                format!("Downloading {} | {:.1}MB/{:.1}MB", release.tag_name, downloaded_mb, total_mb)
            } else {
                format!("Downloading {} | {:.1}MB", release.tag_name, downloaded_mb)
            };
            set_progress(&progress, &msg, pct.min(95));
        }
        file.flush()?;
        drop(file);

        if downloaded == 0 {
            anyhow::bail!("Downloaded file is empty.");
        }
        if header_len < 2 || header != *b"MZ" {
            anyhow::bail!("Downloaded file is not a valid Windows executable.");
        }
        if let Some(expected) = asset.size {
            if expected > 0 && downloaded != expected {
                anyhow::bail!(
                    "Downloaded file size mismatch (expected {expected} bytes, got {downloaded} bytes)."
                );
            }
        }
        Ok(downloaded)
    }
    .await;

    if let Err(err) = download_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }

    set_progress(&progress, "Installing update...", 97);

    // Safe swap with rollback so a failed rename never leaves the user without an exe.
    if app_exe.exists() {
        let _ = std::fs::remove_file(&backup);
        if let Err(err) = std::fs::rename(app_exe, &backup) {
            let _ = std::fs::remove_file(&tmp);
            if is_sharing_or_access_error(&err) && app_exe.exists() {
                return Ok(UpdateOutcome::Busy);
            }
            return Err(err.into());
        }
    }

    if let Err(err) = std::fs::rename(&tmp, app_exe) {
        if backup.exists() {
            let _ = std::fs::rename(&backup, app_exe);
        }
        let _ = std::fs::remove_file(&tmp);
        return Err(err.into());
    }
    let _ = std::fs::remove_file(&backup);

    let state = InstalledState {
        tag: release.tag_name.clone(),
        skip_tag: None,
    };
    let state_tmp = state_path.with_extension("json.tmp");
    let state_bytes = serde_json::to_vec_pretty(&state)?;
    std::fs::write(&state_tmp, state_bytes)?;
    if std::fs::rename(&state_tmp, state_path).is_err() {
        let _ = std::fs::remove_file(state_path);
        std::fs::rename(&state_tmp, state_path)?;
    }

    set_progress(&progress, &format!("Update {} installed. Launching Integrity Launcher...", release.tag_name), 100);
    Ok(UpdateOutcome::Updated(release.tag_name))
}

fn is_file_locked(path: &Path) -> bool {
    match OpenOptions::new().write(true).open(path) {
        Ok(_) => false,
        Err(err) => is_sharing_or_access_error(&err),
    }
}

fn is_sharing_or_access_error(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(5) | Some(32))
}

fn set_progress(progress: &Arc<Mutex<ProgressState>>, message: &str, percent: u32) {
    let mut p = progress.lock().unwrap();
    p.message = message.to_string();
    p.percent = percent;
}

fn print_progress(percent: u32, message: &str) {
    let width = 28usize;
    let pct = percent.min(100) as usize;
    let filled = (pct * width) / 100;
    let empty = width - filled;
    let bar = format!("{}{}", "#".repeat(filled), "-".repeat(empty));
    println!("[{bar}] {pct:>3}% | {message}");
}

fn select_windows_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    let mut best: Option<(i32, &GithubAsset)> = None;
    for asset in assets {
        let name = asset.name.to_lowercase();
        if !name.ends_with(".exe") {
            continue;
        }
        if name.contains("setup")
            || name.contains("installer")
            || name.contains("uninstall")
            || name.contains("bootstrapper")
        {
            continue;
        }
        let mut score = 10;
        if name.contains("windows") {
            score += 6;
        }
        if name.contains("x86_64") || name.contains("x64") || name.contains("amd64") {
            score += 2;
        }
        if name.contains("integrity") {
            score += 5;
        }
        if name.contains("launcher") {
            score += 2;
        }
        if name.contains("portable") {
            score += 3;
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
    cmd.args(std::env::args_os().skip(1));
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
