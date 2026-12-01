use image::{ImageDecoder, ImageFormat};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Cursor, Read, Write},
    path::Path,
    sync::LazyLock,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

pub type Result<T> = std::result::Result<T, String>;
pub const PACK_LIMIT: u64 = 36 * 1024 * 1024;
const PNG_LIMIT: u64 = 8 * 1024 * 1024;
const JSON_LIMIT: u64 = 16 * 1024;
const PNG: &str = "assets/base.png";
const CONFIG: &str = "config.json";
const MANIFEST: &str = "manifest.json";
const BUILTIN_PNG: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/builtin-pet.png"));
static CANONICAL_BUILTIN_PNG: LazyLock<Vec<u8>> =
    LazyLock::new(|| canonical_png(BUILTIN_PNG).expect("valid built-in pet image"));

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pose {
    Normal,
    Happy,
    Bored,
    Tired,
    Starving,
    Sleeping,
}

impl Pose {
    const ALL: [Self; 6] = [Self::Normal, Self::Happy, Self::Bored, Self::Tired, Self::Starving, Self::Sleeping];

    fn entry(self) -> &'static str {
        match self {
            Self::Normal => "assets/normal.png",
            Self::Happy => "assets/happy.png",
            Self::Bored => "assets/bored.png",
            Self::Tired => "assets/tired.png",
            Self::Starving => "assets/starving.png",
            Self::Sleeping => "assets/sleeping.png",
        }
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Config {
    pub name: String,
    pub author: String,
    pub size: u16,
    pub bubbles: bool,
}

impl Config {
    fn check(&self) -> Result<()> {
        for label in [&self.name, &self.author] {
            if label.trim().is_empty() || label.chars().count() > 64 || label.chars().any(char::is_control) {
                return Err("名字与作者须为 1–64 个可显示字符".into());
            }
        }
        if self.size == 0 {
            return Err("形象大小须为正数".into());
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    format_version: u32,
    min_app_version: String,
    files: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct Pet {
    pub config: Config,
    pub png: Vec<u8>,
    pub poses: BTreeMap<Pose, Vec<u8>>,
}

fn msg(e: impl std::fmt::Display) -> String { e.to_string() }

pub fn digest(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

pub fn read_limited(path: &Path) -> Result<Vec<u8>> {
    read_file(path, PACK_LIMIT)
}

pub fn read_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = File::open(path).map_err(msg)?;
    let metadata = file.metadata().map_err(msg)?;
    if !metadata.is_file() { return Err("请选择普通文件".into()); }
    if metadata.len() > limit { return Err("包超过大小限制".into()); }
    let mut buf = Vec::new();
    file.take(limit + 1).read_to_end(&mut buf).map_err(msg)?;
    if buf.len() as u64 > limit { return Err("包超过大小限制".into()); }
    Ok(buf)
}

pub fn read_entry(archive: &mut ZipArchive<Cursor<&[u8]>>, name: &str, limit: u64) -> Result<Vec<u8>> {
    let entry = archive.by_name(name).map_err(|_| format!("缺少 {name}"))?;
    if entry.size() > limit || entry.is_dir() ||
        entry.unix_mode().is_some_and(|m| !matches!(m & 0o170000, 0 | 0o100000)) {
        return Err(format!("不支持的条目或条目过大：{name}"));
    }
    let declared = entry.size();
    let mut data = Vec::new();
    entry.take(declared + 1).read_to_end(&mut data).map_err(msg)?;
    if data.len() as u64 != declared { return Err(format!("条目大小不符：{name}")); }
    Ok(data)
}

pub fn directory_count(bytes: &[u8]) -> Result<usize> {
    // Bound the directory before the ZIP library allocates its index or coalesces duplicate names.
    let end = bytes.last_chunk::<22>().ok_or("ZIP 结束记录不完整")?;
    let size = u32::from_le_bytes(end[12..16].try_into().unwrap()) as usize;
    let start = u32::from_le_bytes(end[16..20].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(end[10..12].try_into().unwrap()) as usize;
    if end[..8] != [80, 75, 5, 6, 0, 0, 0, 0] ||
        end[8..10] != end[10..12] || count > 9 ||
        end[20..] != [0, 0] || size > 8192 || start.checked_add(size) != Some(bytes.len() - 22)
    {
        return Err("需要单卷 ZIP，最多九个条目、目录不超过 8 KiB，且无归档注释".into());
    }
    Ok(count)
}

pub fn canonical_png(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.len() as u64 > PNG_LIMIT { return Err("PNG 超过 8 MiB".into()); }
    let decoder = image::codecs::png::PngDecoder::new(Cursor::new(bytes)).map_err(msg)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > 1024 || h > 1024 {
        return Err("形象尺寸须在 1–1024 像素之间".into());
    }
    let rgba = image::DynamicImage::from_decoder(decoder).map_err(msg)?.into_rgba8();
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba).write_to(&mut output, ImageFormat::Png).map_err(msg)?;
    Ok(output.into_inner())
}

impl Pet {
    pub fn builtin() -> Self {
        Self {
            config: Config {
                name: env!("SHARE_PET_BUILTIN_NAME").into(),
                author: env!("SHARE_PET_BUILTIN_AUTHOR").into(),
                size: 128,
                bubbles: true,
            },
            png: BUILTIN_PNG.to_vec(),
            poses: BTreeMap::new(),
        }
    }

    pub fn replace_legacy_builtin(&mut self) -> Result<bool> {
        if env!("SHARE_PET_BUILTIN_NAME") == "小蓝团"
            || self.config.name != "小蓝团"
            || self.config.author != "share-pet"
            || self.png != canonical_png(include_bytes!("../../assets/blue-pet.png"))?
        {
            return Ok(false);
        }
        let builtin = Self::builtin();
        self.config.name = builtin.config.name;
        self.config.author = builtin.config.author;
        self.png = builtin.png;
        Ok(true)
    }

    pub fn image(&self, pose: Option<Pose>) -> &[u8] {
        pose.and_then(|pose| self.poses.get(&pose)).unwrap_or(&self.png)
    }

    pub fn uses_builtin_art(&self) -> bool {
        self.png == BUILTIN_PNG || self.png == *CANONICAL_BUILTIN_PNG
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > PACK_LIMIT { return Err("包超过 36 MiB".into()); }
        let count = directory_count(bytes)?;
        if count < 3 { return Err("单宠包缺少必需条目".into()); }
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(msg)?;
        if archive.len() != count || archive.file_names().any(|name| {
            ![MANIFEST, CONFIG, PNG].contains(&name) &&
                !Pose::ALL.iter().any(|pose| pose.entry() == name)
        }) {
            return Err("包中包含不支持或重复的条目".into());
        }
        let mut expanded = 0_u64;
        for index in 0..count {
            let size = archive.by_index(index).map_err(msg)?.size();
            expanded = expanded.checked_add(size).filter(|sum| *sum <= PACK_LIMIT)
                .ok_or("解压后超过 36 MiB")?;
        }
        let manifest: Manifest = serde_json::from_slice(&read_entry(&mut archive, MANIFEST, JSON_LIMIT)?).map_err(msg)?;
        let required = semver::Version::parse(&manifest.min_app_version).map_err(msg)?;
        let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).map_err(msg)?;
        if !matches!(manifest.format_version, 1 | 2) ||
            (manifest.format_version == 1 && count != 3) || required > current {
            return Err("包需要其他格式或更高版本的应用".into());
        }
        if manifest.files.len() != count - 1 {
            return Err("文件清单与实际条目数不一致".into());
        }
        let config = read_entry(&mut archive, CONFIG, JSON_LIMIT)?;
        let png = read_entry(&mut archive, PNG, PNG_LIMIT)?;
        check_hash(&manifest, CONFIG, &config)?;
        check_hash(&manifest, PNG, &png)?;
        let config: Config = serde_json::from_slice(&config).map_err(msg)?;
        config.check()?;
        let mut poses = BTreeMap::new();
        for pose in Pose::ALL {
            if archive.file_names().any(|name| name == pose.entry()) {
                let bytes = read_entry(&mut archive, pose.entry(), PNG_LIMIT)?;
                check_hash(&manifest, pose.entry(), &bytes)?;
                poses.insert(pose, canonical_png(&bytes)?);
            }
        }
        Ok(Self { config, png: canonical_png(&png)?, poses })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.config.check()?;
        let config = serde_json::to_vec(&self.config).map_err(msg)?;
        let mut entries = vec![(CONFIG, config.as_slice()), (PNG, self.png.as_slice())];
        entries.extend(self.poses.iter().map(|(pose, bytes)| (pose.entry(), bytes.as_slice())));
        let manifest = Manifest {
            format_version: if self.poses.is_empty() { 1 } else { 2 },
            min_app_version: "0.1.0".into(),
            files: entries.iter().map(|(name, bytes)| ((*name).into(), digest(bytes))).collect(),
        };
        let manifest = serde_json::to_vec(&manifest).map_err(msg)?;
        entries.insert(0, (MANIFEST, &manifest));
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            archive.start_file(name, options).map_err(msg)?;
            archive.write_all(data).map_err(msg)?;
        }
        Ok(archive.finish().map_err(msg)?.into_inner())
    }
}

fn check_hash(manifest: &Manifest, name: &str, bytes: &[u8]) -> Result<()> {
    if manifest.files.get(name).is_none_or(|expected| expected != &digest(bytes)) {
        return Err(format!("文件清单或 SHA-256 不匹配：{name}"));
    }
    Ok(())
}

pub fn preserve_bad(path: &Path) -> Result<()> {
    let parent = path.parent().ok_or("无效配置路径")?;
    let name = path.file_name().ok_or("无效配置文件名")?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(msg)?.as_secs();
    let folder = tempfile::Builder::new().prefix(&format!("damaged-{stamp}-")).tempdir_in(parent).map_err(msg)?;
    std::fs::rename(path, folder.path().join(name)).map_err(msg)?;
    let _ = folder.keep();
    Ok(())
}

pub fn save_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("无效文件路径")?;
    let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(msg)?;
    temp.write_all(bytes).map_err(msg)?;
    temp.as_file().sync_all().map_err(msg)?;
    temp.persist(path).map_err(msg)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_distributed_example() {
        let example = include_bytes!("../../examples/blue-pet.petpack");
        let pet = Pet::parse(example).unwrap();
        assert_eq!(pet.config.name, "小蓝团");
        assert!(pet.config.bubbles);
        assert!(Pet::parse(&pet.encode().unwrap()).is_ok());
    }

    #[test]
    fn roundtrip_and_reject_modified_or_unlisted_data() {
        let builtin = Pet::builtin();
        let bytes = builtin.encode().unwrap();
        let pet = Pet::parse(&bytes).unwrap();
        assert_eq!(pet.config.name, builtin.config.name);
        assert!(Pet::parse(&pet.encode().unwrap()).is_ok());
        let mut changed = bytes.clone();
        let label = builtin.config.author.as_bytes();
        let index = changed.windows(label.len()).position(|w| w == label).unwrap();
        changed[index] = b'X';
        assert!(Pet::parse(&changed).is_err());
        let mut writer = ZipWriter::new_append(Cursor::new(bytes)).unwrap();
        writer.start_file("unlisted.txt", SimpleFileOptions::default()).unwrap();
        let extra = writer.finish().unwrap().into_inner();
        assert!(Pet::parse(&extra).is_err());
    }

    #[test]
    fn preset_update_keeps_custom_art_and_settings() {
        let mut pet = Pet::parse(include_bytes!("../../examples/blue-pet.petpack")).unwrap();
        pet.config.size = 108;
        pet.config.bubbles = false;
        let custom_image = pet.png.clone();
        pet.poses.insert(Pose::Happy, custom_image);
        let replaced = pet.replace_legacy_builtin().unwrap();
        let builtin = Pet::builtin();
        assert_eq!(replaced, builtin.config.name != "小蓝团");
        assert_eq!(pet.config.name, builtin.config.name);
        assert_eq!(pet.config.size, 108);
        assert!(!pet.config.bubbles);
        assert!(pet.poses.contains_key(&Pose::Happy));

        let mut custom = Pet::parse(include_bytes!("../../examples/blue-pet.petpack")).unwrap();
        custom.config.name = "自定义宠物".into();
        assert!(!custom.replace_legacy_builtin().unwrap());
        assert_eq!(custom.config.name, "自定义宠物");
    }

    #[test]
    fn config_and_png_limits() {
        let mut pet = Pet::builtin();
        pet.config.size = 0;
        assert!(pet.encode().is_err());
        assert!(canonical_png(b"not a png").is_err());
        let mut image = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1025, 1).write_to(&mut image, ImageFormat::Png).unwrap();
        assert!(canonical_png(image.get_ref()).is_err());
    }

    #[test]
    fn roundtrip_optional_pose_and_fallback() {
        let mut pet = Pet::builtin();
        let mut image = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 2).write_to(&mut image, ImageFormat::Png).unwrap();
        pet.poses.insert(Pose::Starving, image.into_inner());
        let decoded = Pet::parse(&pet.encode().unwrap()).unwrap();
        assert_eq!(decoded.poses.len(), 1);
        assert_ne!(decoded.image(Some(Pose::Starving)), decoded.png.as_slice());
        assert_eq!(decoded.image(Some(Pose::Sleeping)), decoded.png.as_slice());
    }
}
