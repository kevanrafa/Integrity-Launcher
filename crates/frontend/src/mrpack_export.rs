use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::{Context as _, anyhow, bail};
use flate2::{Compression, write::DeflateEncoder};
use futures::AsyncReadExt;
use gpui::http_client::HttpClient;
use schema::loader::Loader;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

const MODRINTH_VERSION_FILES_URL: &str = "https://api.modrinth.com/v2/version_files";
const HASH_BATCH_SIZE: usize = 100;

#[derive(Clone, Debug)]
pub struct ExportProgress {
    pub amount: f32,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct ExportReport {
    pub path: PathBuf,
    pub found_on_modrinth: Vec<String>,
    pub not_found_on_modrinth: Vec<String>,
    pub lookup_warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ExportSelection {
    pub mods: bool,
    pub config: bool,
    pub resource_packs: bool,
    pub shaders: bool,
    pub other: bool,
}

impl ExportSelection {
    pub fn everything() -> Self {
        Self {
            mods: true,
            config: true,
            resource_packs: true,
            shaders: true,
            other: true,
        }
    }

    fn directories(self) -> Vec<&'static str> {
        let mut directories = Vec::new();
        if self.mods {
            directories.push("mods");
        }
        if self.config {
            directories.extend(["config", "defaultconfigs"]);
        }
        if self.resource_packs {
            directories.push("resourcepacks");
        }
        if self.shaders {
            directories.push("shaderpacks");
        }
        if self.other {
            directories.extend(["kubejs", "scripts", "global_packs", "datapacks"]);
        }
        directories
    }
}

#[derive(Serialize)]
struct ModrinthIndex {
    #[serde(rename = "formatVersion")]
    format_version: u8,
    game: &'static str,
    #[serde(rename = "versionId")]
    version_id: String,
    name: String,
    files: Vec<ModrinthIndexFile>,
    dependencies: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct ModrinthIndexFile {
    path: String,
    hashes: ModrinthIndexHashes,
    downloads: Vec<String>,
    #[serde(rename = "fileSize")]
    file_size: u64,
}

#[derive(Serialize)]
struct ModrinthIndexHashes {
    sha1: String,
}

#[derive(Deserialize)]
struct ModrinthVersionFromHash {
    files: Vec<ModrinthFileFromHash>,
}

#[derive(Deserialize)]
struct ModrinthFileFromHash {
    hashes: HashMap<String, String>,
    url: String,
}

#[derive(Serialize)]
struct ModrinthHashRequest<'a> {
    hashes: &'a [String],
    algorithm: &'static str,
}

struct PreparedFile {
    source: PathBuf,
    path: String,
    size: u64,
    sha1: Option<String>,
    lookup: bool,
}

pub async fn export_instance(
    client: Arc<dyn HttpClient>,
    name: &str,
    minecraft_version: &str,
    loader: Loader,
    loader_version: Option<&str>,
    minecraft_dir: &Path,
    output_path: &Path,
    selection: ExportSelection,
    mut report_progress: impl FnMut(ExportProgress),
) -> anyhow::Result<ExportReport> {
    if !minecraft_dir.is_dir() {
        bail!("The instance .minecraft folder does not exist: {}", minecraft_dir.display());
    }

    let mut dependencies = BTreeMap::from([("minecraft".to_owned(), minecraft_version.to_owned())]);
    let loader_key = match loader {
        Loader::Vanilla => None,
        Loader::Fabric => Some("fabric-loader"),
        Loader::Forge => Some("forge"),
        Loader::NeoForge => Some("neoforge"),
        Loader::Unknown => bail!("This instance uses an unsupported or unknown mod loader."),
    };
    if let Some(loader_key) = loader_key {
        let version = loader_version
            .filter(|version| !version.trim().is_empty())
            .ok_or_else(|| anyhow!("The installed {} version is not recorded by the launcher.", loader.name()))?;
        dependencies.insert(loader_key.to_owned(), version.to_owned());
    }

    let name = name.trim();
    if name.is_empty() {
        bail!("The instance has no name to use for the modpack.");
    }

    let output_dir = output_path.parent().ok_or_else(|| anyhow!("Choose a valid export folder."))?;
    fs::create_dir_all(output_dir)
        .with_context(|| format!("Unable to create export folder {}", output_dir.display()))?;

    if output_path.exists() {
        bail!("A file with that name already exists. Choose a different name.");
    }
    let file_name = output_path.file_name().and_then(|name| name.to_str()).unwrap_or("modpack.mrpack");
    let temp_path = output_dir.join(format!(".{file_name}.{}.tmp", uuid::Uuid::new_v4()));

    report_progress(ExportProgress {
        amount: 0.02,
        message: "Scanning instance files…".to_owned(),
    });
    let mut files = Vec::new();
    for directory in selection.directories() {
        let source_dir = minecraft_dir.join(directory);
        if source_dir.is_dir() {
            collect_files(&source_dir, Path::new(directory), &mut files)?;
        }
    }

    let file_count = files.len();
    for (index, file) in files.iter_mut().enumerate() {
        file.lookup = matches!(file.path.split('/').next(), Some("mods" | "resourcepacks" | "shaderpacks"));
        if file.lookup {
            file.sha1 = Some(sha1_file(&file.source)?);
        }
        if file_count > 0 {
            report_progress(ExportProgress {
                amount: 0.05 + (index + 1) as f32 / file_count as f32 * 0.20,
                message: format!("Preparing files… {}/{}", index + 1, file_count),
            });
        }
    }

    let lookup_files: Vec<_> = files.iter().filter(|file| file.lookup).collect();
    let lookup_hashes: Vec<String> = lookup_files.iter().filter_map(|file| file.sha1.clone()).collect();
    let total_batches = lookup_hashes.len().div_ceil(HASH_BATCH_SIZE).max(1);
    let mut matched_urls = HashMap::new();
    let mut lookup_warnings = Vec::new();
    for (batch_index, batch) in lookup_hashes.chunks(HASH_BATCH_SIZE).enumerate() {
        let body = serde_json::to_vec(&ModrinthHashRequest {
            hashes: batch,
            algorithm: "sha1",
        })?;
        let response = client.post_json(MODRINTH_VERSION_FILES_URL, body.into()).await;
        match response {
            Ok(mut response) if response.status().is_success() => {
                let mut bytes = Vec::new();
                match response.body_mut().read_to_end(&mut bytes).await {
                    Ok(_) => match serde_json::from_slice::<HashMap<String, ModrinthVersionFromHash>>(&bytes) {
                        Ok(versions) => {
                            for (hash, version) in versions {
                                if let Some(file) = version.files.iter().find(|file| {
                                    file.hashes
                                        .get("sha1")
                                        .is_some_and(|file_hash| file_hash.eq_ignore_ascii_case(&hash))
                                }) {
                                    matched_urls.insert(hash.to_ascii_lowercase(), file.url.clone());
                                }
                            }
                        },
                        Err(error) => {
                            lookup_warnings.push(format!("Unable to parse Modrinth lookup response: {error}"))
                        },
                    },
                    Err(error) => lookup_warnings.push(format!("Unable to read Modrinth lookup response: {error}")),
                }
            },
            Ok(response) => lookup_warnings.push(format!("Modrinth lookup returned HTTP {}", response.status())),
            Err(error) => lookup_warnings.push(format!("Modrinth lookup failed: {error}")),
        }
        report_progress(ExportProgress {
            amount: 0.25 + (batch_index + 1) as f32 / total_batches as f32 * 0.45,
            message: format!(
                "Checking files on Modrinth… {}/{}",
                ((batch_index + 1) * HASH_BATCH_SIZE).min(lookup_hashes.len()),
                lookup_hashes.len()
            ),
        });
    }

    let mut report = ExportReport {
        path: output_path.to_path_buf(),
        lookup_warnings,
        ..Default::default()
    };
    let mut index_files = Vec::new();
    let mut matched_file_indices = HashSet::new();
    for (index, file) in files.iter().enumerate() {
        let relative = file.path.clone();
        if let Some(hash) = file.sha1.as_ref()
            && let Some(url) = matched_urls.get(&hash.to_ascii_lowercase())
        {
            index_files.push(ModrinthIndexFile {
                path: relative,
                hashes: ModrinthIndexHashes { sha1: hash.clone() },
                downloads: vec![url.clone()],
                file_size: file.size,
            });
            report.found_on_modrinth.push(file.path.clone());
            matched_file_indices.insert(index);
        } else if file.lookup {
            report.not_found_on_modrinth.push(file.path.clone());
        }
    }

    let result = write_pack(
        &temp_path,
        name,
        dependencies,
        &files,
        &matched_file_indices,
        index_files,
        |completed, total| {
            report_progress(ExportProgress {
                amount: 0.70
                    + if total == 0 {
                        0.30
                    } else {
                        completed as f32 / total as f32 * 0.30
                    },
                message: format!("Compressing pack… {completed}/{total}"),
            })
        },
    );
    if let Err(error) = result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    fs::rename(&temp_path, output_path)
        .with_context(|| format!("Unable to finalize modpack at {}", output_path.display()))?;

    report_progress(ExportProgress {
        amount: 1.0,
        message: "Export complete".to_owned(),
    });
    Ok(report)
}

pub fn default_export_directory() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|user_dirs| user_dirs.download_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join("IntegrityLauncher Exports")
}

pub fn create_output_path(directory: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let stem = safe_file_stem(name.trim().trim_end_matches(".mrpack"));
    if stem.is_empty() {
        bail!("Enter a valid name for the exported modpack.");
    }
    Ok(directory.join(format!("{stem}.mrpack")))
}

fn write_pack(
    path: &Path,
    name: &str,
    dependencies: BTreeMap<String, String>,
    files: &[PreparedFile],
    matched_file_indices: &HashSet<usize>,
    index_files: Vec<ModrinthIndexFile>,
    mut report_progress: impl FnMut(usize, usize),
) -> anyhow::Result<()> {
    let file = File::create(path).with_context(|| format!("Unable to create {}", path.display()))?;
    let mut archive = MrpackZipWriter::new(file);
    let index = ModrinthIndex {
        format_version: 1,
        game: "minecraft",
        version_id: uuid::Uuid::new_v4().to_string(),
        name: name.to_owned(),
        files: index_files,
        dependencies,
    };
    let index_json = serde_json::to_vec_pretty(&index).context("Unable to serialize Modrinth index")?;
    archive.add_bytes("modrinth.index.json", &index_json)?;

    for (index, file) in files.iter().enumerate() {
        if !matched_file_indices.contains(&index) {
            let mut source =
                File::open(&file.source).with_context(|| format!("Unable to open {}", file.source.display()))?;
            let archive_path = format!("overrides/{}", file.path);
            let copied = archive.add_file(&archive_path, &mut source)?;
            if copied != file.size {
                bail!("File changed while exporting: {}", file.source.display());
            }
        }
        report_progress(index + 1, files.len());
    }

    archive.finish().context("Unable to finish the Modrinth modpack archive")?;
    Ok(())
}

fn collect_files(source_dir: &Path, relative_dir: &Path, files: &mut Vec<PreparedFile>) -> anyhow::Result<()> {
    for entry in fs::read_dir(source_dir).with_context(|| format!("Unable to read {}", source_dir.display()))? {
        let entry = entry?;
        let source_path = entry.path();
        let file_type = entry.file_type()?;
        let relative_path = relative_dir.join(entry.file_name());

        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_files(&source_path, &relative_path, files)?;
        } else if file_type.is_file() {
            files.push(PreparedFile {
                source: source_path,
                path: relative_path.to_string_lossy().replace('\\', "/"),
                size: entry.metadata()?.len(),
                sha1: None,
                lookup: false,
            });
        }
    }
    Ok(())
}

fn sha1_file(path: &Path) -> anyhow::Result<String> {
    let mut file = File::open(path).with_context(|| format!("Unable to open {}", path.display()))?;
    let mut hasher = Sha1::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

const ZIP_LOCAL_FILE: u32 = 0x0403_4b50;
const ZIP_CENTRAL_FILE: u32 = 0x0201_4b50;
const ZIP_END_CENTRAL: u32 = 0x0605_4b50;
const ZIP_DATA_DESCRIPTOR: u32 = 0x0807_4b50;
const ZIP_FLAGS: u16 = (1 << 3) | (1 << 11);

struct CentralDirectoryEntry {
    name: Vec<u8>,
    crc32: u32,
    compressed_size: u32,
    uncompressed_size: u32,
    local_header_offset: u32,
}

struct MrpackZipWriter<W> {
    output: W,
    entries: Vec<CentralDirectoryEntry>,
}

impl<W: Write + Seek> MrpackZipWriter<W> {
    fn new(output: W) -> Self {
        Self {
            output,
            entries: Vec::new(),
        }
    }

    fn add_bytes(&mut self, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
        self.add_file(name, &mut std::io::Cursor::new(bytes))?;
        Ok(())
    }

    fn add_file(&mut self, name: &str, input: &mut impl Read) -> anyhow::Result<u64> {
        use crc32fast::Hasher;

        let name = name.as_bytes();
        let name_length = u16::try_from(name.len()).context("A modpack path is too long")?;
        let local_header_offset =
            u32::try_from(self.output.stream_position()?).context("Modpack exceeds the classic ZIP size limit")?;
        write_u32(&mut self.output, ZIP_LOCAL_FILE)?;
        write_u16(&mut self.output, 20)?;
        write_u16(&mut self.output, ZIP_FLAGS)?;
        write_u16(&mut self.output, 8)?;
        write_u16(&mut self.output, 0)?;
        write_u16(&mut self.output, 0)?;
        write_u32(&mut self.output, 0)?;
        write_u32(&mut self.output, 0)?;
        write_u32(&mut self.output, 0)?;
        write_u16(&mut self.output, name_length)?;
        write_u16(&mut self.output, 0)?;
        self.output.write_all(name)?;

        let compressed_data_offset = self.output.stream_position()?;
        let mut encoder = DeflateEncoder::new(&mut self.output, Compression::default());
        let mut hasher = Hasher::new();
        let mut uncompressed_size = 0_u64;
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            let bytes_read = input.read(&mut buffer)?;
            if bytes_read == 0 {
                break;
            }
            hasher.update(&buffer[..bytes_read]);
            uncompressed_size += bytes_read as u64;
            if uncompressed_size > u32::MAX as u64 {
                bail!("A modpack file exceeds the classic ZIP size limit");
            }
            encoder.write_all(&buffer[..bytes_read])?;
        }
        encoder.finish()?;

        let compressed_size = self
            .output
            .stream_position()?
            .checked_sub(compressed_data_offset)
            .ok_or_else(|| anyhow!("Invalid compressed file length"))?;
        let compressed_size =
            u32::try_from(compressed_size).context("A compressed modpack file exceeds the classic ZIP size limit")?;
        let uncompressed_size = uncompressed_size as u32;
        let crc32 = hasher.finalize();

        write_u32(&mut self.output, ZIP_DATA_DESCRIPTOR)?;
        write_u32(&mut self.output, crc32)?;
        write_u32(&mut self.output, compressed_size)?;
        write_u32(&mut self.output, uncompressed_size)?;
        self.entries.push(CentralDirectoryEntry {
            name: name.to_vec(),
            crc32,
            compressed_size,
            uncompressed_size,
            local_header_offset,
        });
        Ok(uncompressed_size as u64)
    }

    fn finish(mut self) -> anyhow::Result<W> {
        let central_directory_offset =
            u32::try_from(self.output.stream_position()?).context("Modpack exceeds the classic ZIP size limit")?;
        for entry in &self.entries {
            write_u32(&mut self.output, ZIP_CENTRAL_FILE)?;
            write_u16(&mut self.output, 20)?;
            write_u16(&mut self.output, 20)?;
            write_u16(&mut self.output, ZIP_FLAGS)?;
            write_u16(&mut self.output, 8)?;
            write_u16(&mut self.output, 0)?;
            write_u16(&mut self.output, 0)?;
            write_u32(&mut self.output, entry.crc32)?;
            write_u32(&mut self.output, entry.compressed_size)?;
            write_u32(&mut self.output, entry.uncompressed_size)?;
            write_u16(&mut self.output, entry.name.len() as u16)?;
            write_u16(&mut self.output, 0)?;
            write_u16(&mut self.output, 0)?;
            write_u16(&mut self.output, 0)?;
            write_u16(&mut self.output, 0)?;
            write_u32(&mut self.output, 0)?;
            write_u32(&mut self.output, entry.local_header_offset)?;
            self.output.write_all(&entry.name)?;
        }

        let central_directory_size = self
            .output
            .stream_position()?
            .checked_sub(central_directory_offset as u64)
            .ok_or_else(|| anyhow!("Invalid ZIP central directory length"))?;
        let central_directory_size =
            u32::try_from(central_directory_size).context("Modpack exceeds the classic ZIP size limit")?;
        let entry_count = u16::try_from(self.entries.len()).context("Too many files in modpack")?;
        write_u32(&mut self.output, ZIP_END_CENTRAL)?;
        write_u16(&mut self.output, 0)?;
        write_u16(&mut self.output, 0)?;
        write_u16(&mut self.output, entry_count)?;
        write_u16(&mut self.output, entry_count)?;
        write_u32(&mut self.output, central_directory_size)?;
        write_u32(&mut self.output, central_directory_offset)?;
        write_u16(&mut self.output, 0)?;
        self.output.flush()?;
        Ok(self.output)
    }
}

fn write_u16(writer: &mut impl Write, value: u16) -> std::io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

fn write_u32(writer: &mut impl Write, value: u32) -> std::io::Result<()> {
    writer.write_all(&value.to_le_bytes())
}

fn safe_file_stem(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|character| {
            if character.is_control() || matches!(character, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                character
            }
        })
        .collect();
    safe.trim_matches(|character| character == ' ' || character == '.').to_owned()
}
