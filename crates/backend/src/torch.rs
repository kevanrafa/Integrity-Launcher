use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, bail};
use bridge::instance::InstanceID;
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
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct TorchInstallState {
    tag: String,
    binary: String,
}

impl BackendState {
    pub async fn launch_torch_instance(self: &Arc<Self>, _id: InstanceID) -> anyhow::Result<()> {
        let torch_dir = self.directories.root_launcher_dir.join("torch-client");
        std::fs::create_dir_all(&torch_dir)?;

        let release: GithubRelease = self
            .redirecting_http_client
            .get("https://api.github.com/repos/torch-client/torch-client/releases/latest")
            .header("User-Agent", "IntegrityLauncher")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("Failed to check Torch Client updates")?
            .error_for_status()
            .context("Torch Client update check returned an error")?
            .json()
            .await
            .context("Failed to parse Torch Client release info")?;

        let state_path = torch_dir.join("installed.json");
        let installed: TorchInstallState = std::fs::read(&state_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();

        let installed_binary = if installed.tag.is_empty() {
            None
        } else {
            let path = torch_dir.join(&installed.binary);
            if path.is_file() { Some(path) } else { None }
        };

        let binary_path = if installed.tag == release.tag_name {
            if let Some(path) = installed_binary {
                self.send.send_info(format!("Torch Client {} is up to date", release.tag_name));
                path
            } else {
                self.download_torch_release(&torch_dir, &release).await?
            }
        } else {
            self.download_torch_release(&torch_dir, &release).await?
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

        let mut cmd = std::process::Command::new(&binary_path);
        cmd.current_dir(binary_path.parent().unwrap_or(&torch_dir));
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());
        cmd.spawn()
            .with_context(|| format!("Failed to start Torch Client at {}", binary_path.display()))?;

        self.send.send_success("Torch Client launched");
        Ok(())
    }

    async fn download_torch_release(&self, torch_dir: &Path, release: &GithubRelease) -> anyhow::Result<PathBuf> {
        let asset = select_torch_asset(&release.assets)
            .context("No compatible Torch Client release asset found for this platform")?;

        self.send.send_info(format!("Downloading Torch Client {}...", release.tag_name));

        let bytes = self
            .redirecting_http_client
            .get(&asset.browser_download_url)
            .header("User-Agent", "IntegrityLauncher")
            .send()
            .await
            .context("Failed to download Torch Client")?
            .error_for_status()
            .context("Torch Client download returned an error")?
            .bytes()
            .await
            .context("Failed to read Torch Client download")?;

        let version_dir = torch_dir.join(&release.tag_name);
        std::fs::create_dir_all(&version_dir)?;

        let out_name = sanitize_asset_name(&asset.name);
        let out_path = version_dir.join(&out_name);

        let binary_path = if out_name.ends_with(".tar.gz") || out_name.ends_with(".tgz") {
            let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes.as_ref()));
            let mut archive = tar::Archive::new(gz);
            archive.unpack(&version_dir)?;
            find_binary(&version_dir).context("Downloaded Torch Client archive did not contain a runnable binary")?
        } else if out_name.ends_with(".zip") {
            let zip_path = version_dir.join("torch-client.zip");
            std::fs::write(&zip_path, &bytes)?;
            let status = std::process::Command::new("unzip")
                .arg("-o")
                .arg(&zip_path)
                .arg("-d")
                .arg(&version_dir)
                .status();
            match status {
                Ok(s) if s.success() => {
                    let _ = std::fs::remove_file(&zip_path);
                    find_binary(&version_dir).context("Downloaded Torch Client zip did not contain a runnable binary")?
                }
                _ => {
                    bail!("Torch Client download was a zip but 'unzip' is not available. Downloaded to {}", zip_path.display());
                }
            }
        } else {
            std::fs::write(&out_path, &bytes)?;
            out_path
        };

        let rel = binary_path.strip_prefix(torch_dir).unwrap_or(&binary_path);
        let state = TorchInstallState {
            tag: release.tag_name.clone(),
            binary: rel.to_string_lossy().to_string(),
        };
        std::fs::write(torch_dir.join("installed.json"), serde_json::to_vec_pretty(&state)?)?;

        self.send.send_success(format!("Torch Client {} ready", release.tag_name));
        Ok(binary_path)
    }
}

fn sanitize_asset_name(name: &str) -> String {
    Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("torch-client")
        .to_string()
}

fn select_torch_asset(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;

    let mut best: Option<(i32, &GithubAsset)> = None;
    for asset in assets {
        let name = asset.name.to_lowercase();
        let mut score = 0i32;

        let os_match = match os {
            "linux" => name.contains("linux"),
            "windows" => name.contains("windows") || name.contains("win"),
            "macos" => name.contains("macos") || name.contains("darwin") || name.contains("apple") || name.contains("osx"),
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
        if name.contains("torch") {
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
        let Ok(entries) = std::fs::read_dir(&dir) else { continue; };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !name.contains("torch") {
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
        if name == "torch-client" || name == "torchclient" || name == "torch" {
            score -= 10;
        }
        if name.contains('.') && !name.ends_with(".appimage") {
            score += 2;
        }
        score
    });
    candidates.into_iter().next()
}
