use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context as _, anyhow, bail};
use flate2::{Compression, write::DeflateEncoder};
use schema::loader::Loader;
use serde::Serialize;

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
    files: Vec<()>,
    dependencies: BTreeMap<String, String>,
}

pub fn export_instance(
    name: &str,
    minecraft_version: &str,
    loader: Loader,
    loader_version: Option<&str>,
    minecraft_dir: &Path,
    output_path: &Path,
    selection: ExportSelection,
) -> anyhow::Result<PathBuf> {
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

    let result = write_pack(
        &temp_path,
        name,
        dependencies,
        minecraft_dir,
        selection,
    );
    if let Err(error) = result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    fs::rename(&temp_path, output_path)
        .with_context(|| format!("Unable to finalize modpack at {}", output_path.display()))?;

    Ok(output_path.to_path_buf())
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
    minecraft_dir: &Path,
    selection: ExportSelection,
) -> anyhow::Result<()> {
    let file = File::create(path).with_context(|| format!("Unable to create {}", path.display()))?;
    let mut archive = MrpackZipWriter::new(file);
    let index = ModrinthIndex {
        format_version: 1,
        game: "minecraft",
        version_id: uuid::Uuid::new_v4().to_string(),
        name: name.to_owned(),
        files: Vec::new(),
        dependencies,
    };
    let index_json = serde_json::to_vec_pretty(&index).context("Unable to serialize Modrinth index")?;
    archive.add_bytes("modrinth.index.json", &index_json)?;

    for directory in selection.directories() {
        let source_dir = minecraft_dir.join(directory);
        if !source_dir.is_dir() {
            continue;
        }
        add_directory(&mut archive, &source_dir, Path::new("overrides").join(directory))?;
    }

    archive.finish().context("Unable to finish the Modrinth modpack archive")?;
    Ok(())
}

fn add_directory(archive: &mut MrpackZipWriter<File>, source_dir: &Path, archive_dir: PathBuf) -> anyhow::Result<()> {
    for entry in fs::read_dir(source_dir).with_context(|| format!("Unable to read {}", source_dir.display()))? {
        let entry = entry?;
        let source_path = entry.path();
        let file_type = entry.file_type()?;
        let archive_path = archive_dir.join(entry.file_name());

        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            add_directory(archive, &source_path, archive_path)?;
        } else if file_type.is_file() {
            let mut file = File::open(&source_path)
                .with_context(|| format!("Unable to open {}", source_path.display()))?;
            let archive_name = archive_path.to_string_lossy().replace('\\', "/");
            let copied = archive
                .add_file(&archive_name, &mut file)
                .with_context(|| format!("Unable to add {} to the modpack", source_path.display()))?;
            if copied != entry.metadata()?.len() {
                bail!("File changed while exporting: {}", source_path.display());
            }
        }
    }
    Ok(())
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
        Self { output, entries: Vec::new() }
    }

    fn add_bytes(&mut self, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
        self.add_file(name, &mut std::io::Cursor::new(bytes))?;
        Ok(())
    }

    fn add_file(&mut self, name: &str, input: &mut impl Read) -> anyhow::Result<u64> {
        use crc32fast::Hasher;

        let name = name.as_bytes();
        let name_length = u16::try_from(name.len()).context("A modpack path is too long")?;
        let local_header_offset = u32::try_from(self.output.stream_position()?)
            .context("Modpack exceeds the classic ZIP size limit")?;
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
        let compressed_size = u32::try_from(compressed_size)
            .context("A compressed modpack file exceeds the classic ZIP size limit")?;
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
        let central_directory_offset = u32::try_from(self.output.stream_position()?)
            .context("Modpack exceeds the classic ZIP size limit")?;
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
        let central_directory_size = u32::try_from(central_directory_size)
            .context("Modpack exceeds the classic ZIP size limit")?;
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


