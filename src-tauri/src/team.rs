use crate::{pack::{self, Pet, Result}, quota::Provider};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, PhysicalPosition, WebviewWindow, WebviewWindowBuilder};

pub const MAX_PETS: u8 = 6;
pub type TeamState = Mutex<Team>;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Entry {
    pub provider: Option<Provider>,
    pub hidden: bool,
}

#[derive(Serialize)]
pub struct TeamRow {
    slot: u8,
    name: String,
    provider: Option<Provider>,
    hidden: bool,
    size: u16,
}

pub struct Team {
    root: PathBuf,
    entries: BTreeMap<u8, Entry>,
    pets: BTreeMap<u8, Pet>,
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
        let mut entries: BTreeMap<u8, Entry> = match std::fs::read(root.join("team.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "小队设置格式有误")?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(_) => return Err("无法读取本地小队配置".into()),
        };
        if entries.keys().any(|id| *id >= MAX_PETS) { return Err("小队最多六只宠物".into()); }
        entries.entry(0).or_insert(Entry { provider: None, hidden: false });
        let mut pets = BTreeMap::new();
        for &slot in entries.keys().filter(|&&slot| slot != 0) {
            let bytes = pack::read_limited(&root.join(format!("pet-{slot}.petpack")))?;
            pets.insert(slot, Pet::parse(&bytes)?);
        }
        Ok(Self { root, entries, pets })
    }

    pub fn get(&self, slot: u8) -> Result<Entry> {
        self.entries.get(&slot).copied().ok_or_else(|| "找不到这只宠物".into())
    }

    pub fn image_source<'a>(&'a self, slot: u8, main: &'a Pet) -> Result<&'a Pet> {
        if slot == 0 { Ok(main) } else { self.pets.get(&slot).ok_or_else(|| "找不到这只宠物".into()) }
    }

    pub fn rows(&self, main: &Pet) -> Vec<TeamRow> {
        self.entries.iter().map(|(&slot, entry)| {
            let pet = self.pets.get(&slot).unwrap_or(main);
            TeamRow { slot, name: pet.config.name.clone(), provider: entry.provider, hidden: entry.hidden, size: pet.config.size }
        }).collect()
    }

    pub fn extra_windows(&self) -> Vec<(u8, String, bool)> {
        self.pets.iter().map(|(&slot, pet)| (slot, pet.config.name.clone(), self.entries[&slot].hidden)).collect()
    }

    pub fn share_members(&self, main: &Pet) -> Vec<(Pet, Option<Provider>)> {
        self.entries.iter().map(|(slot, entry)| {
            (self.pets.get(slot).unwrap_or(main).clone(), entry.provider)
        }).collect()
    }

    fn commit(&mut self, entries: BTreeMap<u8, Entry>) -> Result<()> {
        let data = serde_json::to_vec(&entries).map_err(|_| "小队设置格式无效")?;
        pack::save_atomic(&self.root.join("team.json"), &data)?;
        self.entries = entries;
        Ok(())
    }

    pub fn add(&mut self, mut pet: Pet, provider: Option<Provider>) -> Result<(u8, String)> {
        let slot = (1..MAX_PETS).find(|id| !self.entries.contains_key(id)).ok_or("小队最多六只宠物")?;
        let prefix: String = pet.config.name.chars().take(60).collect();
        pet.config.name = format!("{prefix} {}", slot + 1);
        let path = self.root.join(format!("pet-{slot}.petpack"));
        pack::save_atomic(&path, &pet.encode()?)?;
        let mut entries = self.entries.clone();
        entries.insert(slot, Entry { provider, hidden: false });
        self.commit(entries)?;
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

    pub fn resize(&mut self, slot: u8, size: u16) -> Result<()> {
        let pet = self.pets.get_mut(&slot).ok_or("找不到这只宠物")?;
        let mut next = pet.clone();
        next.config.size = size;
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
    fn team_positions_bindings_and_six_pet_limit_persist() {
        let dir = tempfile::tempdir().unwrap();
        let mut team = Team::open(dir.path().into()).unwrap();
        let main = Pet::builtin();
        for slot in 1..MAX_PETS {
            assert_eq!(team.add(main.clone(), Some(Provider::DeepSeek)).unwrap().0, slot);
        }
        assert!(team.add(main.clone(), None).is_err());
        team.update(1, Entry { provider: Some(Provider::OpenRouter), hidden: true }).unwrap();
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
            assert_eq!(team.add(main.clone(), Some(Provider::DeepSeek)).unwrap().0, slot);
        }
        team.update(2, Entry { provider: Some(Provider::DeepSeek), hidden: true }).unwrap();
        assert!(team.remove(0).is_err());
        assert!(team.remove(2).unwrap());
        assert!(team.remove(2).is_err());
        assert!(!root.join("pet-2.petpack").exists());
        assert_eq!(team.share_members(&main).len(), usize::from(MAX_PETS - 1));
        let mut restored = Team::open(root.into()).unwrap();
        assert!(restored.get(2).is_err());
        assert_eq!(restored.get(3).unwrap().provider, Some(Provider::DeepSeek));
        assert_eq!(restored.add(main, Some(Provider::OpenRouter)).unwrap().0, 2);
        let restored = Team::open(root.into()).unwrap();
        assert_eq!(restored.get(2).unwrap().provider, Some(Provider::OpenRouter));
        assert!(!restored.get(2).unwrap().hidden);
    }

    #[test]
    fn secondary_size_is_validated_and_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let mut team = Team::open(dir.path().into()).unwrap();
        let main = Pet::builtin();
        let (slot, _) = team.add(main.clone(), None).unwrap();
        team.resize(slot, 640).unwrap();
        assert!(team.resize(slot, 0).is_err());
        let restored = Team::open(dir.path().into()).unwrap();
        assert_eq!(restored.image_source(slot, &main).unwrap().config.size, 640);
        assert_eq!(restored.image_source(0, &main).unwrap().config.size, 128);
    }
}
