use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use futures::AsyncReadExt;
use gpui::http_client::HttpClient;
use serde::Deserialize;

const REPOSITORY_ARCHIVE_URL: &str =
    "https://codeload.github.com/kevanrafa/Modpackornews/tar.gz/refs/heads/main";
const NEWS_URL: &str = "https://raw.githubusercontent.com/kevanrafa/Modpackornews/main/news.md";
pub const LAUNCHER_URL: &str = "https://kevanrafa.github.io/Integrity-Modpack/api/launcher.json";

#[derive(Clone, Debug)]
pub struct GitHubEntry {
    pub name: String,
    pub size: u64,
    pub download_url: Option<String>,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct IntegrityNewsItem {
    pub title: Option<Arc<str>>,
    pub content: Option<Arc<str>>,
    pub timestamp: Option<Arc<str>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct IntegrityLauncherInfo {
    #[serde(default, alias = "version")]
    pub latest: Option<Arc<str>>,
    #[serde(
        default,
        alias = "release",
        alias = "release_url",
        alias = "download_url",
        alias = "update_url"
    )]
    pub release_url: Option<Arc<str>>,
    #[serde(default)]
    pub maintenance: bool,
    #[serde(default, alias = "message", alias = "maintenanceMessage")]
    pub maintenance_message: Option<Arc<str>>,
}

pub async fn fetch_modpack_files(client: Arc<dyn HttpClient>) -> anyhow::Result<Vec<GitHubEntry>> {
    let archive_bytes = fetch_bytes(client, REPOSITORY_ARCHIVE_URL).await?;
    let decoder = flate2::read::GzDecoder::new(archive_bytes.as_slice());
    let mut archive = tar::Archive::new(decoder);
    let mut entries = Vec::new();
    for item in archive.entries().context("Invalid GitHub repository archive")? {
        let item = item.context("Unable to read a file from the repository archive")?;
        if !item.header().entry_type().is_file() {
            continue;
        }
        let path = item.path().context("Invalid path in repository archive")?;
        let relative_path = path.components().skip(1).collect::<std::path::PathBuf>();
        let Some(name) = relative_path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".mrpack") {
            continue;
        }
        let encoded_path = relative_path
            .to_string_lossy()
            .replace('\\', "/")
            .split('/')
            .map(urlencoding::encode)
            .collect::<Vec<_>>()
            .join("/");
        entries.push(GitHubEntry {
            name: name.to_owned(),
            size: item.size(),
            download_url: Some(format!(
                "https://raw.githubusercontent.com/kevanrafa/Modpackornews/main/{encoded_path}"
            )),
            kind: "file".to_owned(),
        });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(entries)
}

pub async fn load_news(client: Arc<dyn HttpClient>) -> anyhow::Result<Vec<IntegrityNewsItem>> {
    let content = fetch_text(client, NEWS_URL).await?;
    Ok(vec![IntegrityNewsItem {
        title: Some(Arc::from("Integrity News")),
        content: Some(content),
        timestamp: None,
    }])
}

pub async fn load_launcher_info(client: Arc<dyn HttpClient>) -> anyhow::Result<IntegrityLauncherInfo> {
    fetch_json(client, LAUNCHER_URL).await
}

pub fn current_launcher_version() -> &'static str {
    option_env!("INTEGRITY_LAUNCHER_VERSION")
        .or(option_env!("PANDORA_RELEASE_VERSION"))
        .unwrap_or("0.0.0-dev")
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    version_parts(latest) > version_parts(current)
}

async fn fetch_json<T>(client: Arc<dyn HttpClient>, url: &'static str) -> anyhow::Result<T>
where
    T: for<'de> Deserialize<'de>,
{
    let body = fetch_text(client, url).await?;
    serde_json::from_str(&body).with_context(|| format!("Invalid JSON from {url}"))
}

async fn fetch_text(client: Arc<dyn HttpClient>, url: &'static str) -> anyhow::Result<Arc<str>> {
    let body = fetch_bytes(client, url).await?;
    String::from_utf8(body)
        .map(Arc::<str>::from)
        .context("Response contained invalid UTF-8")
}

async fn fetch_bytes(client: Arc<dyn HttpClient>, url: &'static str) -> anyhow::Result<Vec<u8>> {
    let mut response = client.get(url, ().into(), true).await.map_err(|error| anyhow!(error))?;
    if !response.status().is_success() {
        return Err(anyhow!("Request failed with status {}: {url}", response.status()));
    }

    let mut body = Vec::new();
    response
        .body_mut()
        .read_to_end(&mut body)
        .await
        .with_context(|| format!("Unable to read response from {url}"))?;

    Ok(body)
}

fn version_parts(version: &str) -> Vec<u32> {
    version
        .trim_start_matches('v')
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u32>().ok())
        .collect()
}
