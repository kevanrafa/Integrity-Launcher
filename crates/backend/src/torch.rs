use std::sync::Arc;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::Context;
use bridge::{instance::InstanceID, modal_action::ProgressTracker, safe_path::SafePath};
use command::{PandoraCommand, PandoraStdioReadMode, PandoraStdioWriteMode};
use futures::StreamExt;
use rc_zip_sync::ReadZip;
use serde::Deserialize;

use crate::BackendState;

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    size: usize,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct IntegrityClientInstallState {
    tag: String,
    binary: String,
}

impl BackendState {
    pub async fn launch_integrity_client_instance(
        self: &Arc<Self>,
        id: InstanceID,
        tracker: &ProgressTracker,
    ) -> anyhow::Result<()> {
        let client_dir = self.directories.root_launcher_dir.join("integrity-client");
        std::fs::create_dir_all(&client_dir)?;

        let release: GithubRelease = self
            .redirecting_http_client
            .get("https://api.github.com/repos/kevanrafa/Integrity-client/releases/latest")
            .header("User-Agent", "IntegrityLauncher")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("Failed to check Integrity Client updates")?
            .error_for_status()
            .context("Integrity Client update check returned an error")?
            .json()
            .await
            .context("Failed to parse Integrity Client release info")?;

        let state_path = client_dir.join("installed.json");
        let installed: IntegrityClientInstallState = std::fs::read(&state_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();

        let installed_binary = if installed.tag.is_empty() {
            None
        } else {
            let path = client_dir.join(&installed.binary);
            if path.is_file() { Some(path) } else { None }
        };

        let binary_path = if installed.tag == release.tag_name {
            if let Some(path) = installed_binary {
                self.send.send_info(format!("Integrity Client {} is up to date", release.tag_name));
                path
            } else {
                self.download_integrity_release(&client_dir, &release, tracker).await?
            }
        } else {
            self.download_integrity_release(&client_dir, &release, tracker).await?
        };

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(&binary_path) {
                let mut perms = meta.permissions();
                perms.set_mode(0o755);
                let _ = std::fs::set_permissions(&binary_path, perms);
            }
        }

        tracker.set_title("Starting Integrity Client".into());
        tracker.set_count(0);
        tracker.set_total(0);
        tracker.notify();

        let mut cmd = PandoraCommand::new(binary_path.clone());
        cmd.current_dir(binary_path.parent().unwrap_or(&client_dir));
        cmd.stdin(PandoraStdioWriteMode::Null);
        cmd.stdout(PandoraStdioReadMode::Null);
        cmd.stderr(PandoraStdioReadMode::Null);
        let child = cmd
            .spawn()
            .await
            .with_context(|| format!("Failed to start Integrity Client at {}", binary_path.display()))?;

        if let Some(instance) = self.instance_state.write().instances.get_mut(id) {
            instance.processes.push(child.process);
            instance.update_session();
            self.quit_coordinator.set_can_quit(false);
        }

        self.send.send_success("Integrity Client launched");
        Ok(())
    }

    async fn download_integrity_release(
        &self,
        client_dir: &Path,
        release: &GithubRelease,
        tracker: &ProgressTracker,
    ) -> anyhow::Result<PathBuf> {
        let asset = select_integrity_asset(&release.assets)
            .context("No compatible Integrity Client release asset found for this platform")?;

        self.send.send_info(format!("Downloading Integrity Client {}...", release.tag_name));

        let response = self
            .redirecting_http_client
            .get(&asset.browser_download_url)
            .header("User-Agent", "IntegrityLauncher")
            .send()
            .await
            .context("Failed to download Integrity Client")?
            .error_for_status()
            .context("Integrity Client download returned an error")?;

        let version_dir = client_dir.join(&release.tag_name);
        std::fs::create_dir_all(&version_dir)?;

        let out_name = sanitize_asset_name(&asset.name);
        let out_path = version_dir.join(&out_name);
        let total_size = response
            .content_length()
            .and_then(|size| usize::try_from(size).ok())
            .unwrap_or(asset.size);
        tracker.set_title(format!("Downloading Integrity Client {}", release.tag_name).into());
        tracker.set_count(0);
        tracker.set_total(total_size);
        tracker.notify();

        let mut output = File::create(&out_path).with_context(|| format!("Failed to create {}", out_path.display()))?;
        let mut stream = response.bytes_stream();
        let mut downloaded_size = 0usize;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("Failed to read Integrity Client download")?;
            output
                .write_all(&chunk)
                .with_context(|| format!("Failed to write {}", out_path.display()))?;
            downloaded_size = downloaded_size.saturating_add(chunk.len());
            tracker.add_count(chunk.len());
            tracker.set_title(
                format!(
                    "Downloading Integrity Client {} ({} / {})",
                    release.tag_name,
                    format_size(downloaded_size),
                    format_size(total_size),
                )
                .into(),
            );
            tracker.notify();
        }
        output.flush().with_context(|| format!("Failed to flush {}", out_path.display()))?;
        drop(output);

        let normalized_name = out_name.to_ascii_lowercase();
        let binary_path = if normalized_name.ends_with(".tar.gz") || normalized_name.ends_with(".tgz") {
            tracker.set_title("Extracting Integrity Client".into());
            tracker.set_count(0);
            tracker.set_total(0);
            tracker.notify();
            let gz = flate2::read::GzDecoder::new(File::open(&out_path)?);
            let mut archive = tar::Archive::new(gz);
            archive.unpack(&version_dir)?;
            find_binary(&version_dir).context("Downloaded Integrity Client archive did not contain a runnable binary")?
        } else if normalized_name.ends_with(".zip") {
            tracker.set_title("Extracting Integrity Client".into());
            tracker.set_count(0);
            tracker.set_total(0);
            tracker.notify();
            extract_zip(&out_path, &version_dir)?;
            let _ = std::fs::remove_file(&out_path);
            find_binary(&version_dir).context("Downloaded Integrity Client zip did not contain a runnable binary")?
        } else {
            out_path
        };

        let rel = binary_path.strip_prefix(client_dir).unwrap_or(&binary_path);
        let state = IntegrityClientInstallState {
            tag: release.tag_name.clone(),
            binary: rel.to_string_lossy().to_string(),
        };
        std::fs::write(client_dir.join("installed.json"), serde_json::to_vec_pretty(&state)?)?;

        self.send.send_success(format!("Integrity Client {} ready", release.tag_name));
        Ok(binary_path)
    }
}

fn extract_zip(zip_path: &Path, destination: &Path) -> anyhow::Result<()> {
    let archive_file =
        File::open(zip_path).with_context(|| format!("Failed to open Integrity Client archive {}", zip_path.display()))?;
    let archive = archive_file.read_zip().context("Failed to read Integrity Client zip archive")?;

    for entry in archive.entries() {
        let Some(path) = SafePath::new(&entry.name) else {
            log::warn!("Skipping unsafe path in Integrity Client zip: {}", entry.name);
            continue;
        };
        let output_path = path.to_path(destination);

        match entry.kind() {
            rc_zip_sync::rc_zip::EntryKind::Directory => {
                std::fs::create_dir_all(&output_path)
                    .with_context(|| format!("Failed to create {}", output_path.display()))?;
            },
            rc_zip_sync::rc_zip::EntryKind::File => {
                if let Some(parent) = output_path.parent() {
                    std::fs::create_dir_all(parent)
                        .with_context(|| format!("Failed to create {}", parent.display()))?;
                }
                let mut output = File::create(&output_path)
                    .with_context(|| format!("Failed to create {}", output_path.display()))?;
                std::io::copy(&mut entry.reader(), &mut output)
                    .with_context(|| format!("Failed to extract {}", output_path.display()))?;
            },
            rc_zip_sync::rc_zip::EntryKind::Symlink => {
                log::warn!("Skipping symlink in Integrity Client zip: {}", entry.name);
            },
        }
    }

    Ok(())
}

fn sanitize_asset_name(name: &str) -> String {
    Path::new(name).file_name().and_then(|s| s.to_str()).unwrap_or("integrity-client").to_string()
}

fn format_size(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;

    if bytes >= MIB as usize {
        format!("{:.1} MB", bytes as f64 / MIB)
    } else if bytes >= KIB as usize {
        format!("{:.1} KB", bytes as f64 / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn select_integrity_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;

    let mut best: Option<(i32, &GithubAsset)> = None;
    for asset in assets {
        let name = asset.name.to_lowercase();
        let mut score = 0i32;

        let os_match = match os {
            "linux" => name.contains("linux"),
            "windows" => {
                name.contains("windows")
                    || name.contains("win32")
                    || name.contains("win64")
                    || name.starts_with("win-")
                    || name.contains("-win-")
            },
            "macos" => {
                name.contains("macos") || name.contains("darwin") || name.contains("apple") || name.contains("osx")
            },
            _ => false,
        };
        if !os_match {
            continue;
        }
        score += 10;

        let arch_match = match arch {
            "x86_64" => name.contains("x86_64") || name.contains("amd64") || name.contains("x64"),
            "aarch64" => name.contains("aarch64") || name.contains("arm64"),
            _ => true,
        };
        if arch_match {
            score += 5;
        } else {
            score -= 2;
        }

        if name.ends_with(".appimage") {
            score += 3;
        }
        if name.ends_with(".tar.gz") || name.ends_with(".tgz") || name.ends_with(".zip") {
            score += 1;
        }
        if name.contains("integrity") {
            score += 2;
        } else if name.contains("torch") {
            score += 1;
        }

        if best.map(|(b, _)| score > b).unwrap_or(true) {
            best = Some((score, asset));
        }
    }

    best.map(|(_, asset)| asset)
}

fn find_binary(dest: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut stack = vec![dest.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            if !name.contains("integrity") && !name.contains("torch") {
                continue;
            }
            if name.ends_with(".so") || name.ends_with(".dll") || name.ends_with(".dylib") || name.ends_with(".pdb") {
                continue;
            }
            candidates.push(path);
        }
    }

    candidates.sort_by_key(|p| {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
        let mut score = 0i32;
        if name == "integrity-client" || name == "integrity_client" || name == "integrityclient"
            || name == "torch-client" || name == "torchclient" || name == "torch" {
            score -= 10;
        }
        if name.contains('.') && !name.ends_with(".appimage") {
            score += 2;
        }
        score
    });
    candidates.into_iter().next()
}
