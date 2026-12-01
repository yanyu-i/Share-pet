use crate::{pack::{self, Pet, Result}, quota::Provider};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex, time::SystemTime};
use tauri::{AppHandle, PhysicalPosition, WebviewWindow, WebviewWindowBuilder};

pub const MAX_PETS: u8 = 6;
pub type TeamState = Mutex<Team>;

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub struct Entry {
    pub provider: Option<Provider>,
    pub hidden: bool,
    #[serde(default)]
    pub(crate) generation: Option<u128>,
    #[serde(skip)]
    pub sleeping: bool,
    #[serde(skip)]
    pub passthrough: bool,
}

impl Entry {
    pub fn new(provider: Option<Provider>) -> Self {
        Self { provider, generation: Some(SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos()), ..Self::default() }
    }
}

#[derive(Serialize)]
pub struct TeamRow {
    slot: u8,
    name: String,
    provider: Option<Provider>,
    hidden: bool,
    size: u16,
    settings_key: String,
    sleeping: bool,
    passthrough: bool,
}

pub struct Team {
    root: PathBuf,
    entries: BTreeMap<u8, Entry>,
    pets: BTreeMap<u8, Pet>,
    can_save: bool,
}

pub fn valid_name(value: &str) -> Result<String> {
    let name = value.trim();
    if name.is_empty() || name.chars().count() > 64 || value.chars().any(|ch| ch.is_control() || matches!(ch,
        '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')) {
        return Err("名称须为 1–64 个字符，且不能包含控制或不可见的格式字符".into());
    }
    Ok(name.into())
}

pub fn window_label(slot: u8) -> String {
    if slot == 0 { "pet".into() } else { format!("pet-{slot}") }
}

pub fn pet_slot(label: &str) -> Option<u8> {
    if label == "pet" { return Some(0); }
    label.strip_prefix("pet-")?.parse::<u8>().ok().filter(|id| (1..MAX_PETS).contains(id))
}

impl Team {
    pub fn open(root: PathBuf) -> Result<Self> {
        Self::read(root, None)
    }

    pub fn recover(root: PathBuf, issues: &mut Vec<String>) -> Result<Self> {
        Self::read(root, Some(issues))
    }

    fn read(root: PathBuf, mut issues: Option<&mut Vec<String>>) -> Result<Self> {
        let path = root.join("team.json");
        let mut can_save = true;
        let loaded = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<BTreeMap<u8, Entry>>(&bytes).map_err(|_| "小队设置格式有误"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(_) => Err("无法读取本地小队配置"),
        }.and_then(|entries| {
            if entries.keys().any(|id| *id >= MAX_PETS) { return Err("小队最多六只宠物"); }
            Ok(entries)
        });
        let mut entries = match loaded {
            Ok(entries) => entries,
            Err(error) => {
                let Some(issues) = issues.as_deref_mut() else { return Err(error.into()); };
                can_save = pack::preserve_bad(&path).is_ok();
                issues.push(format!("team.json：{error}。{}", if can_save { "已备份原设置" } else { "原文件保留，暂不能保存小队设置" }));
                BTreeMap::new()
            }
        };
        entries.entry(0).or_default();
        let mut pets = BTreeMap::new();
        for &slot in entries.keys().filter(|&&slot| slot != 0) {
            let path = root.join(format!("pet-{slot}.petpack"));
            match pack::read_limited(&path).and_then(|bytes| Pet::parse(&bytes)) {
                Ok(pet) => { pets.insert(slot, pet); }
                Err(error) => {
                    let Some(issues) = issues.as_deref_mut() else { return Err(error); };
                    if path.exists() { let _ = pack::preserve_bad(&path); }
                    issues.push(format!("已跳过 pet-{slot}.petpack，保留槽位以便恢复：{error}"));
                }
            }
        }
        Ok(Self { root, entries, pets, can_save })
    }

    pub fn get(&self, slot: u8) -> Result<Entry> {
        self.entries.get(&slot).copied().ok_or_else(|| "找不到这只宠物".into())
    }

    pub fn runtime(&mut self, slot: u8) -> Result<&mut Entry> {
        self.entries.get_mut(&slot).ok_or_else(|| "找不到这只宠物".into())
    }

    pub fn settings_key(&self, slot: u8, entry: Entry) -> String {
        let profile = self.root.file_name().unwrap_or_default().to_string_lossy();
        if let Some(generation) = entry.generation {
            format!("{profile}:{slot}:{generation}")
        } else {
            format!("legacy:{profile}:{slot}")
        }
    }

    pub fn image_source<'a>(&'a self, slot: u8, main: &'a Pet) -> Result<&'a Pet> {
        if slot == 0 { Ok(main) } else { self.pets.get(&slot).ok_or_else(|| "找不到这只宠物".into()) }
    }

    pub fn rows(&self, main: &Pet) -> Vec<TeamRow> {
        self.entries.iter().filter(|(slot, _)| **slot == 0 || self.pets.contains_key(slot)).map(|(&slot, entry)| {
            let pet = self.pets.get(&slot).unwrap_or(main);
            TeamRow { slot, name: pet.config.name.clone(), provider: entry.provider, hidden: entry.hidden,
                size: pet.config.size, settings_key: self.settings_key(slot, *entry),
                sleeping: entry.sleeping, passthrough: entry.passthrough }
        }).collect()
    }

    pub fn extra_windows(&self) -> Vec<(u8, String, bool)> {
        self.pets.iter().map(|(&slot, pet)| (slot, pet.config.name.clone(), self.entries[&slot].hidden)).collect()
    }

    pub fn share_members(&self, main: &Pet) -> Vec<(Pet, Option<Provider>)> {
        self.entries.iter().filter(|(slot, _)| **slot == 0 || self.pets.contains_key(slot)).map(|(slot, entry)| {
            (self.pets.get(slot).unwrap_or(main).clone(), entry.provider)
        }).collect()
    }

    fn commit(&mut self, entries: BTreeMap<u8, Entry>) -> Result<()> {
        if !self.can_save { return Err("请先备份无法读取的 team.json".into()); }
        let data = serde_json::to_vec(&entries).map_err(|_| "小队设置格式无效")?;
        pack::save_atomic(&self.root.join("team.json"), &data)?;
        self.entries = entries;
        Ok(())
    }

    pub fn add(&mut self, mut pet: Pet, provider: Option<Provider>, name: Option<String>) -> Result<(u8, String)> {
        if !self.can_save { return Err("请先备份无法读取的 team.json".into()); }
        let slot = (1..MAX_PETS).find(|id| !self.entries.contains_key(id) && !self.root.join(format!("pet-{id}.petpack")).exists()).ok_or("小队最多六只宠物")?;
        let prefix: String = pet.config.name.chars().take(60).collect();
        pet.config.name = match name.filter(|name| !name.trim().is_empty() || name.chars().any(char::is_control)) {
            Some(name) => valid_name(&name)?,
            None => format!("{prefix} {}", slot + 1),
        };
        let path = self.root.join(format!("pet-{slot}.petpack"));
        pack::save_atomic(&path, &pet.encode()?)?;
        let mut entries = self.entries.clone();
        entries.insert(slot, Entry::new(provider));
        if let Err(error) = self.commit(entries) {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        let name = pet.config.name.clone();
        self.pets.insert(slot, pet);
        Ok((slot, name))
    }

    pub fn update(&mut self, slot: u8, entry: Entry) -> Result<()> {
        self.get(slot)?;
        let mut entries = self.entries.clone();
        entries.insert(slot, entry);
        self.commit(entries)
    }

    pub fn rename(&mut self, slot: u8, name: String) -> Result<()> {
        self.edit_pet(slot, |pet| { pet.config.name = name; Ok(()) })
    }

    pub fn resize(&mut self, slot: u8, size: u16) -> Result<()> {
        self.edit_pet(slot, |pet| { pet.config.size = size; Ok(()) })
    }

    pub fn edit_pet(&mut self, slot: u8, edit: impl FnOnce(&mut Pet) -> Result<()>) -> Result<()> {
        let pet = self.pets.get_mut(&slot).ok_or("找不到这只宠物")?;
        let mut next = pet.clone();
        edit(&mut next)?;
        pack::save_atomic(&self.root.join(format!("pet-{slot}.petpack")), &next.encode()?)?;
        *pet = next;
        Ok(())
    }

    pub fn remove(&mut self, slot: u8) -> Result<bool> {
        if slot == 0 { return Err("主宠不能删除".into()); }
        self.get(slot)?;
        let mut entries = self.entries.clone();
        entries.remove(&slot);
        self.commit(entries)?;
        self.pets.remove(&slot);
        let cleanup = std::fs::remove_file(self.root.join(format!("pet-{slot}.petpack")));
        Ok(!cleanup.is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound))
    }
}

pub fn create_window(app: &AppHandle, slot: u8, name: String, hidden: bool) -> Result<WebviewWindow> {
    let mut config = app.config().app.windows.iter().find(|w| w.label == "pet")
        .ok_or("缺少桌宠窗口设置")?.clone();
    config.label = window_label(slot);
    config.title = name;
    config.visible = !hidden;
    let window = WebviewWindowBuilder::from_config(app, &config)
        .and_then(|builder| builder.build()).map_err(|_| "无法创建桌宠窗口")?;
    place(&window, slot)?;
    Ok(window)
}

pub fn place(window: &WebviewWindow, slot: u8) -> Result<()> {
    let fail = |_| "无法召回桌宠窗口".to_string();
    window.center().map_err(fail)?;
    if slot == 0 { return Ok(()); }
    let Some(monitor) = window.current_monitor().map_err(fail)? else { return Ok(()); };
    let (dx, dy) = [(0,0), (205,0), (-205,0), (0,282), (205,282), (-205,282)][slot as usize];
    let position = window.outer_position().map_err(fail)?;
    let size = window.outer_size().map_err(fail)?;
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let x = (position.x + (dx as f64 * scale).round() as i32)
        .clamp(work.position.x, work.position.x + work.size.width.saturating_sub(size.width) as i32);
    let y = (position.y + (dy as f64 * scale).round() as i32)
        .clamp(work.position.y, work.position.y + work.size.height.saturating_sub(size.height) as i32);
    window.set_position(PhysicalPosition::new(x, y)).map_err(fail)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_pet_settings_identity_survives_reload_but_not_slot_reuse() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut team = Team::open(root.into()).unwrap();
        let pet = Pet::builtin();
        let (one, _) = team.add(pet.clone(), None, None).unwrap();
        let (two, _) = team.add(pet.clone(), None, None).unwrap();
        let key = team.settings_key(one, team.get(one).unwrap());
        assert_ne!(key, team.settings_key(two, team.get(two).unwrap()));
        team.runtime(one).unwrap().sleeping = true;
        team.runtime(one).unwrap().passthrough = true;
        assert!(!team.get(two).unwrap().sleeping);
        assert!(!team.get(two).unwrap().passthrough);
        let mut saved = Team::open(root.into()).unwrap();
        assert_eq!(key, saved.settings_key(one, saved.get(one).unwrap()));
        assert!(!saved.get(one).unwrap().passthrough);
        saved.remove(one).unwrap();
        let (reused, _) = saved.add(pet, None, None).unwrap();
        assert_eq!(reused, one);
        assert_ne!(key, saved.settings_key(reused, saved.get(reused).unwrap()));
    }

    #[test]
    fn names_persist_and_allow_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut team = Team::open(root.into()).unwrap();
        let main = Pet::builtin();
        let name = valid_name(" 小鱼 ").unwrap();
        let (one, _) = team.add(main.clone(), None, Some(name.clone())).unwrap();
        let (two, _) = team.add(main.clone(), None, None).unwrap();
        team.rename(two, name.clone()).unwrap();
        let reopened = Team::open(root.into()).unwrap();
        assert_eq!(reopened.rows(&main)[usize::from(one)].name, name);
        assert_eq!(reopened.rows(&main)[usize::from(two)].name, name);
        assert!(valid_name("鱼".repeat(64).as_str()).is_ok());
        for name in [" ".into(), "鱼".repeat(65), "a\u{202e}b".into(), "a\nb".into()] {
            assert!(valid_name(&name).is_err());
        }
    }

    #[test]
    fn recovery_keeps_missing_slot_on_next_save() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let main = Pet::builtin();
        let mut team = Team::open(root.into()).unwrap();
        let (slot, _) = team.add(main.clone(), None, None).unwrap();
        let path = root.join("pet-1.petpack");
        std::fs::write(&path, b"broken").unwrap();
        let mut issues = Vec::new();
        let mut recovered = Team::recover(root.into(), &mut issues).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(recovered.rows(&main).len(), 1);
        assert_eq!(recovered.add(main, None, None).unwrap().0, 2);
        assert!(Team::recover(root.into(), &mut Vec::new()).unwrap().get(slot).is_ok());
        assert!(std::fs::read_dir(root).unwrap().flatten().any(|entry| {
            std::fs::read(entry.path().join("pet-1.petpack")).is_ok_and(|bytes| bytes == b"broken")
        }));
    }

    #[test]
    fn team_positions_bindings_and_six_pet_limit_persist() {
        let dir = tempfile::tempdir().unwrap();
        let mut team = Team::open(dir.path().into()).unwrap();
        let main = Pet::builtin();
        for slot in 1..MAX_PETS {
            assert_eq!(team.add(main.clone(), Some(Provider::DeepSeek), None).unwrap().0, slot);
        }
        assert!(team.add(main.clone(), None, None).is_err());
        team.update(1, Entry { provider: Some(Provider::OpenRouter), hidden: true, ..team.get(1).unwrap() }).unwrap();
        let reopened = Team::open(dir.path().into()).unwrap();
        assert_eq!(reopened.rows(&main).len(), usize::from(MAX_PETS));
        assert_eq!(reopened.get(1).unwrap().provider, Some(Provider::OpenRouter));
        assert!(reopened.get(1).unwrap().hidden);
        assert_eq!(pet_slot(&window_label(5)), Some(5));
    }

    #[test]
    fn removed_pet_stays_deleted_and_its_slot_can_be_reused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut team = Team::open(root.into()).unwrap();
        let main = Pet::builtin();
        for slot in 1..MAX_PETS {
            assert_eq!(team.add(main.clone(), Some(Provider::DeepSeek), None).unwrap().0, slot);
        }
        team.update(2, Entry { provider: Some(Provider::DeepSeek), hidden: true, ..team.get(2).unwrap() }).unwrap();
        assert!(team.remove(0).is_err());
        assert!(team.remove(2).unwrap());
        assert!(team.remove(2).is_err());
        assert!(!root.join("pet-2.petpack").exists());
        assert_eq!(team.share_members(&main).len(), usize::from(MAX_PETS - 1));
        let mut restored = Team::open(root.into()).unwrap();
        assert!(restored.get(2).is_err());
        assert_eq!(restored.get(3).unwrap().provider, Some(Provider::DeepSeek));
        assert_eq!(restored.add(main, Some(Provider::OpenRouter), None).unwrap().0, 2);
        let restored = Team::open(root.into()).unwrap();
        assert_eq!(restored.get(2).unwrap().provider, Some(Provider::OpenRouter));
        assert!(!restored.get(2).unwrap().hidden);
    }

    #[test]
    fn secondary_size_is_validated_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let mut team = Team::open(dir.path().into()).unwrap();
        let main = Pet::builtin();
        let (slot, _) = team.add(main.clone(), None, None).unwrap();
        team.resize(slot, 640).unwrap();
        assert!(team.resize(slot, 0).is_err());
        let restored = Team::open(dir.path().into()).unwrap();
        assert_eq!(restored.image_source(slot, &main).unwrap().config.size, 640);
        assert_eq!(restored.image_source(0, &main).unwrap().config.size, 128);
    }
}
