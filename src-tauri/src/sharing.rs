use crate::{pack::{self, Pet, Result}, quota::Provider, team::{Entry, Team, MAX_PETS}};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, BTreeSet}, io::{Cursor, Write}, path::{Path, PathBuf}};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

pub const TEAM_LIMIT: u64 = 192 * 1024 * 1024;
const MANIFEST: &str = "team-manifest.json";
const PROFILE: &str = "active-profile";
const PROFILES: &str = "profiles";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    path: String,
    sha256: String,
    provider: Option<Provider>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format_version: u8,
    providers: BTreeSet<Provider>,
    pets: Vec<Member>,
}

pub struct Bundle {
    pub pets: Vec<(Pet, Option<Provider>)>,
    pub providers: BTreeSet<Provider>,
}

pub enum Content {
    Single(Pet),
    Team(Bundle),
}

impl Content {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() as u64 > TEAM_LIMIT { return Err("宠物包超过 192 MiB".into()); }
        let count = pack::directory_count(bytes)?;
        let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| "无法打开宠物包")?;
        if archive.len() != count { return Err("宠物包含重复或错误条目".into()); }
        if !archive.file_names().any(|name| name == MANIFEST) {
            return Ok(Self::Single(Pet::parse(bytes)?));
        }
        let manifest: Manifest = serde_json::from_slice(&pack::read_entry(&mut archive, MANIFEST, 4096)?)
            .map_err(|_| "小队包的清单格式无效")?;
        if manifest.format_version != 1 || !(1..=MAX_PETS as usize).contains(&manifest.pets.len())
            || count != manifest.pets.len() + 1 {
            return Err("小队包的版本或宠物数量不受支持".into());
        }
        for index in 0..count {
            let entry = archive.by_index(index).map_err(|_| "无法检查小队包条目")?;
            if entry.compression() != CompressionMethod::Stored {
                return Err("小队包外层只支持不压缩的 ZIP 条目".into());
            }
        }
        let mut pets = Vec::new();
        let mut providers = manifest.providers;
        for (index, member) in manifest.pets.into_iter().enumerate() {
            if member.path != member_path(index) { return Err("小队包的条目路径不合法".into()); }
            let bytes = pack::read_entry(&mut archive, &member.path, pack::PACK_LIMIT)?;
            verify_digest(&bytes, &member.sha256)?;
            pets.push((Pet::parse(&bytes)?, member.provider));
            providers.extend(member.provider);
        }
        Ok(Self::Team(Bundle { pets, providers }))
    }

    pub fn first(&self) -> &Pet {
        match self { Self::Single(pet) => pet, Self::Team(bundle) => &bundle.pets[0].0 }
    }
}

fn member_path(index: usize) -> String { format!("pets/{index}.petpack") }

pub fn export_team(pets: &[(Pet, Option<Provider>)], mut providers: BTreeSet<Provider>) -> Result<Vec<u8>> {
    if !(1..=MAX_PETS as usize).contains(&pets.len()) { return Err("请分享一到六只宠物".into()); }
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut members = Vec::new();
    let mut total = 0;
    for (index, (pet, provider)) in pets.iter().enumerate() {
        let data = pet.encode()?;
        total += data.len() as u64;
        if total > TEAM_LIMIT - 8192 { return Err("小队包超过 192 MiB".into()); }
        let path = member_path(index);
        zip.start_file(&path, options).map_err(|e| e.to_string())?;
        zip.write_all(&data).map_err(|e| e.to_string())?;
        members.push(Member { path, sha256: pack::digest(&data), provider: *provider });
        providers.extend(*provider);
    }
    let manifest = Manifest { format_version: 1, providers, pets: members };
    zip.start_file(MANIFEST, options).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec(&manifest).map_err(|e| e.to_string())?;
    zip.write_all(&json).map_err(|e| e.to_string())?;
    Ok(zip.finish().map_err(|e| e.to_string())?.into_inner())
}

pub fn link_digest(uri: &str) -> Result<String> {
    // Windows Shell adds a slash to the path when handing off this URL.
    let value = uri.strip_prefix("pet://import?sha256=")
        .or_else(|| uri.strip_prefix("pet://import/?sha256="))
        .ok_or("分享链接格式不支持")?;
    if value.len() != 64 || !value.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("分享链接缺少有效的 SHA-256".into());
    }
    Ok(value.to_ascii_lowercase())
}

pub fn verify_digest(bytes: &[u8], expected: &str) -> Result<()> {
    if pack::digest(bytes) != expected { return Err("SHA-256 不匹配，请选择分享页下载的原始宠物包".into()); }
    Ok(())
}

pub fn active_root(base: &Path) -> Result<PathBuf> {
    let pointer = base.join(PROFILE);
    if !pointer.exists() { return Ok(base.to_owned()); }
    let bytes = pack::read_file(&pointer, 96)?;
    let name = std::str::from_utf8(&bytes).map_err(|_| "小队位置记录无效")?;
    if !name.starts_with("team-") || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
        return Err("小队位置记录无效".into());
    }
    let root = base.join(PROFILES).join(name);
    if !root.is_dir() { return Err("当前小队位置不存在".into()); }
    Ok(root)
}

pub fn apply_team(base: &Path, bundle: &Bundle) -> Result<(Team, PathBuf)> {
    if active_root(base).is_err() { pack::preserve_bad(&base.join(PROFILE))?; }
    let profiles = base.join(PROFILES);
    std::fs::create_dir_all(&profiles).map_err(|e| e.to_string())?;
    let staged = tempfile::Builder::new().prefix("team-").tempdir_in(&profiles).map_err(|e| e.to_string())?;
    let saved = staged.path().join("active.petpack");
    let mut entries = BTreeMap::new();
    for (slot, (pet, provider)) in bundle.pets.iter().enumerate() {
        let path = if slot == 0 { saved.clone() } else { staged.path().join(format!("pet-{slot}.petpack")) };
        pack::save_atomic(&path, &pet.encode()?)?;
        entries.insert(slot as u8, Entry { provider: *provider, hidden: false });
    }
    let json = serde_json::to_vec(&entries).map_err(|e| e.to_string())?;
    pack::save_atomic(&staged.path().join("team.json"), &json)?;
    let team = Team::open(staged.path().to_owned())?;
    let folder = staged.path().file_name().and_then(|s| s.to_str()).ok_or("暂存小队路径无效")?;
    // Select the fully prepared profile with a single atomic pointer replacement.
    pack::save_atomic(&base.join(PROFILE), folder.as_bytes())?;
    let _ = staged.keep();
    Ok((team, saved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_legacy_package_and_round_trips_bindings() {
        let single = include_bytes!("../../examples/blue-pet.petpack");
        assert!(matches!(Content::parse(single).unwrap(), Content::Single(_)));
        let mut pet = Pet::builtin();
        let team = vec![(pet.clone(), None), {
            pet.config.name = "专属宠".into();
            (pet, Some(Provider::DeepSeek))
        }];
        let bytes = export_team(&team, BTreeSet::from([Provider::DeepSeek, Provider::OpenRouter])).unwrap();
        let Content::Team(bundle) = Content::parse(&bytes).unwrap() else { panic!("expected team") };
        assert_eq!(bundle.pets[1].0.config.name, "专属宠");
        assert_eq!(bundle.pets[1].1, Some(Provider::DeepSeek));
        assert_eq!(bundle.providers.len(), 2);
        let dir = tempfile::tempdir().unwrap();
        let (_, saved) = apply_team(dir.path(), &bundle).unwrap();
        assert_eq!(saved.parent().unwrap(), active_root(dir.path()).unwrap());
        assert_eq!(Team::open(active_root(dir.path()).unwrap()).unwrap().get(1).unwrap().provider, Some(Provider::DeepSeek));
    }

    #[test]
    fn rejects_wrong_valid_package_and_malformed_links() {
        let a = Pet::builtin().encode().unwrap();
        let mut pet = Pet::builtin();
        pet.config.name = "另一个包".into();
        let b = pet.encode().unwrap();
        let hash = pack::digest(&a);
        assert_eq!(link_digest(&format!("pet://import?sha256={hash}")).unwrap(), hash);
        assert_eq!(link_digest(&format!("pet://import/?sha256={hash}")).unwrap(), hash);
        assert!(link_digest(&format!("pet://import?sha256={hash}&path=C:/")).is_err());
        assert!(verify_digest(&b, &hash).is_err());
        assert!(verify_digest(&a, &hash).is_ok());
    }
}
