#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod pack;
mod quota;
mod team;
mod sharing;
mod autostart;

use base64::{engine::general_purpose::STANDARD, Engine};
use pack::{Config, Pet, Pose};
use quota::{Preferences, Provider, Quota};
use sharing::Content;
use team::{Team, TeamState};
use serde::Serialize;
use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};
use tauri::{menu::{Menu, MenuItem}, tray::TrayIconBuilder, AppHandle, Emitter, Manager, State, WebviewWindow, WebviewWindowBuilder, WindowEvent};

type Result<T> = pack::Result<T>;

struct Preview {
    path: PathBuf,
    id: String,
    bytes: usize,
    content: Content,
}

struct Desk {
    pet: Pet,
    pending: Option<Preview>,
    issue: Option<String>,
    saved: PathBuf,
    can_save_pet: bool,
    app_data: PathBuf,
    expected_hash: Option<String>,
    wizard: Vec<Provider>,
    started_at: Instant,
}

impl Desk {
    fn save_pet(&self, pet: &Pet) -> Result<()> {
        if !self.can_save_pet { return Err("请先备份无法读取的主宠文件".into()); }
        pack::save_atomic(&self.saved, &pet.encode()?)
    }

    fn restore_preset(&mut self) -> Result<()> {
        if self.pet.uses_builtin_art() && self.pet.poses.is_empty() { return Ok(()); }
        if !self.can_save_pet { return Err("请先备份无法读取的主宠文件".into()); }
        let preset = Pet::builtin();
        let mut pet = self.pet.clone();
        pet.config.author = preset.config.author;
        pet.png = preset.png;
        pet.poses.clear();
        pack::save_atomic(&self.saved.with_file_name("active-before-preset.petpack"), &self.pet.encode()?)?;
        self.save_pet(&pet)?;
        self.pet = pet;
        Ok(())
    }
}

type Shared = Mutex<Desk>;

#[derive(Serialize)]
struct View {
    config: Config,
    image: String,
}

impl From<&Pet> for View {
    fn from(pet: &Pet) -> Self {
        Self { config: pet.config.clone(), image: png_url(&pet.png) }
    }
}

fn png_url(bytes: &[u8]) -> String { format!("data:image/png;base64,{}", STANDARD.encode(bytes)) }

#[derive(Serialize)]
struct Card {
    id: String,
    file: String,
    bytes: usize,
    pet: View,
    members: Option<Vec<SharedMember>>,
}

#[derive(Serialize)]
struct SharedMember {
    name: String,
    author: String,
    size: u16,
    bubbles: bool,
    provider: Option<Provider>,
}

#[derive(Serialize)]
struct Snapshot {
    pet: View,
    preview: Option<Card>,
    sleeping: bool,
    passthrough: bool,
    issue: Option<String>,
    pose: Pose,
    quota_alert: Option<String>,
    balance: Option<(String, String, bool)>,
    custom_pose: bool,
    builtin_art: bool,
    main_pet: bool,
    settings_key: String,
    keyboard: Option<String>,
    expected_hash: Option<String>,
    wizard: Vec<Provider>,
}

fn window(app: &AppHandle, label: &str) -> Result<WebviewWindow> {
    app.get_webview_window(label).ok_or_else(|| format!("找不到窗口 {label}"))
}

fn changed(app: &AppHandle) { let _ = app.emit("desk-changed", ()); }

fn quota_changed(app: &AppHandle) {
    let _ = app.emit("quota-changed", ());
    changed(app);
}

async fn refresh_quota(app: &AppHandle, manual: bool) {
    let quota = app.state::<Quota>();
    let (a, b, c, d) = tokio::join!(
        quota.refresh(Provider::DeepSeek, manual),
        quota.refresh(Provider::KimiCn, manual),
        quota.refresh(Provider::KimiGlobal, manual),
        quota.refresh(Provider::OpenRouter, manual),
    );
    if [a,b,c,d].into_iter().any(|result| matches!(result, Ok(true))) {
        quota_changed(app);
    }
}

#[tauri::command]
fn quota_report(quota: State<Quota>) -> Result<quota::Report> { quota.report() }

#[tauri::command]
async fn quota_refresh(app: AppHandle) { refresh_quota(&app, true).await; }

#[tauri::command]
async fn quota_connect(app: AppHandle, provider: Provider, key: String) -> Result<()> {
    let result = app.state::<Quota>().connect(provider, key).await;
    quota_changed(&app);
    result
}

#[tauri::command]
fn quota_disconnect(app: AppHandle, quota: State<Quota>, provider: Provider) -> Result<()> {
    quota.disconnect(provider)?;
    quota_changed(&app);
    Ok(())
}

#[tauri::command]
fn quota_preferences(app: AppHandle, quota: State<Quota>, preferences: Preferences) -> Result<()> {
    quota.configure(preferences)?;
    quota_changed(&app);
    Ok(())
}

#[tauri::command]
fn pet_activity(app: AppHandle) -> Result<()> {
    tauri::async_runtime::spawn(async move { refresh_quota(&app, true).await; });
    Ok(())
}

fn show_settings(app: &AppHandle) -> Result<()> {
    let w = window(app, "settings")?;
    w.show()
        .and_then(|_| w.unminimize())
        .and_then(|_| w.set_always_on_top(true))
        .and_then(|_| w.set_focus())
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn settings(app: AppHandle) -> Result<()> {
    show_settings(&app)?;
    pet_activity(app)
}

fn resting(elapsed: Duration) -> bool {
    elapsed.as_secs() % (50 * 60) >= 40 * 60
}

fn desktop_pose(sleeping: bool, mood: Option<Pose>, elapsed: Duration) -> Pose {
    if sleeping || mood == Some(Pose::Starving) { Pose::Sleeping }
    else if mood == Some(Pose::Happy) { Pose::Happy }
    else if resting(elapsed) { Pose::Tired }
    else { Pose::Normal }
}

#[test]
fn timed_rest_cycles_and_yields_to_quota_events() {
    let at = |minutes: u64| Duration::from_secs(minutes * 60);
    assert_eq!(desktop_pose(false, None, at(39)), Pose::Normal);
    assert_eq!(desktop_pose(false, None, at(40)), Pose::Tired);
    assert_eq!(desktop_pose(false, None, at(49)), Pose::Tired);
    assert_eq!(desktop_pose(false, None, at(50)), Pose::Normal);
    assert_eq!(desktop_pose(false, None, at(90)), Pose::Tired);
    assert_eq!(desktop_pose(false, Some(Pose::Happy), at(44)), Pose::Happy);
    assert_eq!(desktop_pose(false, Some(Pose::Starving), at(44)), Pose::Sleeping);
}

#[tauri::command]
fn snapshot(state: State<Shared>, quota: State<Quota>, team_state: State<TeamState>, window: WebviewWindow) -> Result<Snapshot> {
    let desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    let team = team_state.lock().map_err(|_| "小队状态不可用")?;
    let slot = team::pet_slot(window.label()).unwrap_or(0);
    let source = team.image_source(slot, &desk.pet)?;
    let preview = if window.label() == "settings" {
        desk.pending.as_ref().map(|p| Card {
            id: p.id.clone(), file: p.path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            bytes: p.bytes, pet: View::from(p.content.first()),
            members: match &p.content {
                Content::Single(_) => None,
                Content::Team(bundle) => Some(bundle.pets.iter().map(|(pet, provider)| SharedMember {
                    name: pet.config.name.clone(), author: pet.config.author.clone(), size: pet.config.size,
                    bubbles: pet.config.bubbles, provider: *provider,
                }).collect()),
            },
        })
    } else { None };
    let entry = team.get(slot)?;
    let (mood, quota_alert) = quota.mood(entry.provider);
    let pose = desktop_pose(entry.sleeping, mood, desk.started_at.elapsed());
    let pet = View {
        config: source.config.clone(),
        image: png_url(source.image((window.label() != "settings").then_some(pose))),
    };
    Ok(Snapshot { pet, preview, sleeping: entry.sleeping,
        passthrough: entry.passthrough, issue: desk.issue.clone(), pose, quota_alert,
        balance: quota.balance_text(entry.provider),
        custom_pose: source.poses.contains_key(&pose),
        builtin_art: source.uses_builtin_art(),
        main_pet: slot == 0,
        settings_key: team.settings_key(slot, entry),
        keyboard: source.poses.get(&Pose::Bored).map(|bytes| png_url(bytes)),
        expected_hash: (window.label() == "settings").then(|| desk.expected_hash.clone()).flatten(),
        wizard: if window.label() == "settings" { desk.wizard.clone() } else { Vec::new() },
    })
}

#[derive(Serialize)]
struct PosePreview {
    image: String,
    custom: bool,
    preset_art: bool,
}

#[tauri::command]
fn pose_preview(state: State<Shared>, team: State<TeamState>, slot: u8, pose: Option<Pose>) -> Result<PosePreview> {
    let desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    let team = team.lock().map_err(|_| "小队状态不可用")?;
    let pet = team.image_source(slot, &desk.pet)?;
    Ok(PosePreview {
        image: png_url(pet.image(pose)),
        custom: pose.is_some_and(|pose| pet.poses.contains_key(&pose)),
        preset_art: slot == 0 || pet.uses_builtin_art(),
    })
}

fn apply_pet_image(pet: &mut Pet, pose: Option<Pose>, png: Option<Vec<u8>>) -> Result<()> {
    match (pose, png) {
        (Some(pose), Some(bytes)) => { pet.poses.insert(pose, bytes); }
        (Some(pose), None) => { pet.poses.remove(&pose); }
        (None, Some(bytes)) => {
            pet.png = bytes;
            pet.poses.remove(&Pose::Normal);
        }
        (None, None) => return Err("请先选择基础图像".into()),
    }
    Ok(())
}

#[test]
fn changing_an_existing_pets_image_only_updates_that_pet() {
    let dir = tempfile::tempdir().unwrap();
    let mut team = Team::open(dir.path().into()).unwrap();
    let main = Pet::builtin();
    let (slot, _) = team.add(main.clone(), None, None).unwrap();
    let image = pack::canonical_png(include_bytes!("../../assets/blue-pet.png")).unwrap();
    team.edit_pet(slot, |pet| apply_pet_image(pet, Some(Pose::Happy), Some(image.clone()))).unwrap();
    let saved = Team::open(dir.path().into()).unwrap();
    assert_eq!(saved.image_source(slot, &main).unwrap().image(Some(Pose::Happy)), image);
    assert!(saved.image_source(0, &main).unwrap().poses.is_empty());
}

#[tauri::command]
async fn set_pet_image(app: AppHandle, slot: u8, pose: Option<Pose>, png: Option<String>) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let png = png.as_deref().map(decode_pet_image).transpose()?;
        if slot == 0 {
            let shared = app.state::<Shared>();
            let mut desk = shared.lock().map_err(|_| "桌宠状态不可用")?;
            let mut pet = desk.pet.clone();
            apply_pet_image(&mut pet, pose, png)?;
            desk.save_pet(&pet)?;
            desk.pet = pet;
            desk.issue = None;
        } else {
            app.state::<TeamState>().lock().map_err(|_| "小队状态不可用")?
                .edit_pet(slot, |pet| apply_pet_image(pet, pose, png))?;
        }
        changed(&app);
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn restore_main_preset(app: AppHandle) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<Shared>().lock().map_err(|_| "桌宠状态不可用")?.restore_preset()?;
        changed(&app);
        Ok(())
    }).await.map_err(|error| error.to_string())?
}

#[test]
fn restore_preset_preserves_main_settings_and_backs_up_custom_art() {
    let dir = tempfile::tempdir().unwrap();
    let mut custom = Pet::builtin();
    custom.config.name = "我的宠物".into();
    custom.config.size = 230;
    custom.config.bubbles = false;
    custom.png = pack::canonical_png(include_bytes!("../../assets/blue-pet.png")).unwrap();
    custom.poses.insert(Pose::Sleeping, custom.png.clone());
    let root = dir.path().to_owned();
    let mut desk = Desk { pet: custom, pending: None, issue: None,
        saved: root.join("active.petpack"), can_save_pet: true, app_data: root.clone(), expected_hash: None,
        wizard: Vec::new(), started_at: Instant::now() };
    desk.restore_preset().unwrap();
    desk.restore_preset().unwrap();
    let saved = Pet::parse(&pack::read_limited(&desk.saved).unwrap()).unwrap();
    assert!(saved.uses_builtin_art());
    assert!(saved.poses.is_empty());
    assert_eq!(saved.config.name, "我的宠物");
    assert_eq!(saved.config.size, 230);
    assert!(!saved.config.bubbles);
    let backup = Pet::parse(&pack::read_limited(&root.join("active-before-preset.petpack")).unwrap()).unwrap();
    assert!(!backup.uses_builtin_art());
    assert!(backup.poses.contains_key(&Pose::Sleeping));
}

fn decode_pet_image(url: &str) -> Result<Vec<u8>> {
    let encoded = url.strip_prefix("data:image/png;base64,").ok_or("图像须为 PNG")?;
    if encoded.len() > 12 * 1024 * 1024 { return Err("图像过大".into()); }
    let bytes = STANDARD.decode(encoded).map_err(|_| "图像数据无效")?;
    pack::canonical_png(&bytes)
}

fn prepare_new_pet(mut pet: Pet, mut images: BTreeMap<Pose, String>) -> Result<Pet> {
    if let Some(base) = images.remove(&Pose::Normal) {
        pet.png = decode_pet_image(&base)?;
        pet.poses.clear();
        pet.config.author = "本机用户".into();
    }
    for (pose, image) in images {
        pet.poses.insert(pose, decode_pet_image(&image)?);
    }
    Ok(pet)
}

#[test]
fn custom_new_pet_keeps_its_own_images_after_reload() {
    let dir = tempfile::tempdir().unwrap();
    let mut team = Team::open(dir.path().into()).unwrap();
    let mut main = Pet::builtin();
    main.poses.insert(Pose::Sleeping, main.png.clone());
    let custom = include_bytes!("../../assets/blue-pet.png");
    let images = BTreeMap::from([(Pose::Normal, png_url(custom)), (Pose::Happy, png_url(custom))]);
    let pet = prepare_new_pet(main.clone(), images).unwrap();
    let (slot, _) = team.add(pet, None, Some("新图桌宠".into())).unwrap();
    let saved = Team::open(dir.path().into()).unwrap();
    let pet = saved.image_source(slot, &main).unwrap();
    assert!(main.uses_builtin_art());
    assert!(!pet.uses_builtin_art());
    assert_eq!(pet.image(Some(Pose::Sleeping)), pack::canonical_png(custom).unwrap());
    assert_eq!(pet.poses.len(), 1);
    assert_eq!(pet.image(Some(Pose::Happy)), pet.png);
    assert!(prepare_new_pet(main, BTreeMap::from([(Pose::Normal, "invalid".into())])).is_err());
}

fn load_preview(app: &AppHandle, path: PathBuf, expected: Option<String>) -> Result<()> {
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("petpack")) {
        return Err("请选择 .petpack 文件".into());
    }
    let bytes = pack::read_file(&path, sharing::TEAM_LIMIT)?;
    if let Some(hash) = &expected { sharing::verify_digest(&bytes, hash)?; }
    let sha256 = expected.clone().unwrap_or_else(|| pack::digest(&bytes));
    let content = Content::parse(&bytes)?;
    let preview = Preview { id: sha256, bytes: bytes.len(), content, path };
    let state = app.state::<Shared>();
    let mut desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    if desk.expected_hash != expected { return Ok(()); }
    desk.pending = Some(preview);
    desk.issue = None;
    drop(desk);
    changed(app);
    Ok(())
}

fn report(app: &AppHandle, message: String) {
    if let Ok(mut desk) = app.state::<Shared>().lock() {
        desk.issue = Some(message);
        desk.pending = None;
    }
    let _ = show_settings(app);
    changed(app);
}

#[tauri::command]
async fn pick_pack(app: AppHandle) -> Result<()> {
    let expected = app.state::<Shared>().lock().map_err(|_| "桌宠状态不可用")?.expected_hash.clone();
    pick_local_pack(app, expected).await
}

async fn pick_local_pack(app: AppHandle, expected: Option<String>) -> Result<()> {
    let owner = window(&app, "settings")?;
    if let Some(file) = rfd::AsyncFileDialog::new().set_parent(&owner)
        .add_filter("宠物包", &["petpack"]).pick_file().await {
        let path = file.path().to_owned();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = load_preview(&app, path, expected.clone()) {
                if app.state::<Shared>().lock().is_ok_and(|desk| desk.expected_hash == expected) {
                    report(&app, e);
                }
            }
        }).await.map_err(|e| e.to_string())?;
    } else if expected.is_some() {
        // A cold-start settings window can miss the notification before the dialog opened.
        changed(&app);
    }
    Ok(())
}

#[tauri::command]
fn cancel_share(app: AppHandle, state: State<Shared>) -> Result<()> {
    let mut desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    desk.pending = None;
    desk.expected_hash = None;
    desk.issue = None;
    drop(desk);
    changed(&app);
    Ok(())
}

#[tauri::command]
fn finish_wizard(app: AppHandle, state: State<Shared>) -> Result<()> {
    state.lock().map_err(|_| "桌宠状态不可用")?.wizard.clear();
    changed(&app);
    Ok(())
}

type TeamWindows = (String, Vec<(u8, String, bool)>);

fn commit_preview(app: &AppHandle, id: &str, install: bool) -> Result<Option<TeamWindows>> {
    let state = app.state::<Shared>();
    let mut desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    let preview = desk.pending.as_ref().filter(|p| p.id == id).ok_or("预览已变化，请重新确认")?;
    let mut windows = None;
    if install {
        let active = preview.content.first().clone();
        if let Content::Team(bundle) = &preview.content {
            let team_state = app.state::<TeamState>();
            let mut team = team_state.lock().map_err(|_| "小队状态不可用")?;
            let connected = app.state::<Quota>().connected()?;
            let wizard = bundle.providers.difference(&connected).copied().collect();
            let (installed, saved) = sharing::apply_team(&desk.app_data, bundle)?;
            windows = Some((active.config.name.clone(), installed.extra_windows()));
            *team = installed;
            desk.saved = saved;
            desk.can_save_pet = true;
            desk.wizard = wizard;
        } else {
            desk.save_pet(&active)?;
            app.state::<TeamState>().lock().map_err(|_| "小队状态不可用")?.runtime(0)?.sleeping = false;
        }
        desk.pet = active;
    }
    desk.pending = None;
    desk.expected_hash = None;
    desk.issue = None;
    Ok(windows)
}

#[tauri::command]
async fn finish_preview(app: AppHandle, id: String, install: bool) -> Result<bool> {
    let handle = app.clone();
    let windows = tauri::async_runtime::spawn_blocking(move || commit_preview(&handle, &id, install))
        .await.map_err(|e| e.to_string())??;
    if let Err(error) = sync_installed_windows(&app, windows, install) {
        report(&app, format!("宠物包已保存。部分窗口未能刷新，重启应用即可恢复。{error}"));
        return Ok(false);
    }
    changed(&app);
    Ok(true)
}

fn sync_installed_windows(app: &AppHandle, windows: Option<TeamWindows>, install: bool) -> Result<()> {
    if let Some((main, extras)) = windows {
        let window = window(app, "pet")?;
        window.set_title(&main).map_err(|e| e.to_string())?;
        window.set_ignore_cursor_events(false).and_then(|_| window.show()).map_err(|e| e.to_string())?;
        for (label, current) in app.webview_windows() {
            if let Some(slot) = team::pet_slot(&label).filter(|id| *id != 0) {
                if !extras.iter().any(|(id, _, _)| *id == slot) {
                    current.destroy().map_err(|e| e.to_string())?;
                }
            }
        }
        for (slot, name, hidden) in extras {
            if let Some(existing) = app.get_webview_window(&team::window_label(slot)) {
                existing.set_title(&name).and_then(|_| existing.set_ignore_cursor_events(false))
                    .and_then(|_| if hidden { existing.hide() } else { existing.show() }).map_err(|e| e.to_string())?;
            } else {
                team::create_window(app, slot, name, hidden)?;
            }
        }
    } else if install {
        let name = app.state::<Shared>().lock().map_err(|_| "桌宠状态不可用")?.pet.config.name.clone();
        window(app, "pet")?.set_title(&name).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn export_pack(app: AppHandle) -> Result<bool> {
    let bytes = app.state::<Shared>().lock().map_err(|_| "桌宠状态不可用")?.pet.encode()?;
    let owner = window(&app, "settings")?;
    let file = rfd::AsyncFileDialog::new().set_parent(&owner).set_file_name("share-pet.petpack")
        .add_filter("宠物包", &["petpack"]).save_file().await;
    if let Some(file) = file {
        if !file.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("petpack")) {
            return Err("请使用 .petpack 扩展名保存".into());
        }
        pack::save_atomic(file.path(), &bytes)?;
        return Ok(true);
    }
    Ok(false)
}

#[derive(Serialize)]
struct ExportedTeam { file: String, sha256: String }

#[tauri::command]
async fn export_team(app: AppHandle) -> Result<Option<ExportedTeam>> {
    let (members, providers) = {
        let state = app.state::<Shared>();
        let desk = state.lock().map_err(|_| "桌宠状态不可用")?;
        let team = app.state::<TeamState>();
        let members = team.lock().map_err(|_| "小队状态不可用")?.share_members(&desk.pet);
        let providers = if members.iter().any(|(_, provider)| provider.is_none()) {
            app.state::<Quota>().connected()?
        } else { Default::default() };
        (members, providers)
    };
    let owner = window(&app, "settings")?;
    let Some(file) = rfd::AsyncFileDialog::new().set_parent(&owner).set_file_name("share-pet-team.petpack")
        .add_filter("宠物包", &["petpack"]).save_file().await else { return Ok(None); };
    let path = file.path().to_owned();
    if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("petpack")) {
        return Err("请使用 .petpack 扩展名保存".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = sharing::export_team(&members, providers)?;
        pack::save_atomic(&path, &bytes)?;
        Ok(Some(ExportedTeam {
            file: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            sha256: pack::digest(&bytes),
        }))
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn toggle_passthrough(app: AppHandle, state: State<TeamState>, slot: u8) -> Result<()> {
    let mut team = state.lock().map_err(|_| "小队状态不可用")?;
    let entry = team.runtime(slot)?;
    let next = !entry.passthrough;
    window(&app, &team::window_label(slot))?.set_ignore_cursor_events(next).map_err(|e| e.to_string())?;
    entry.passthrough = next;
    drop(team);
    changed(&app);
    Ok(())
}

fn restore_interaction(app: &AppHandle) -> Result<()> {
    let state = app.state::<TeamState>();
    let mut team = state.lock().map_err(|_| "小队状态不可用")?;
    for (label, pet) in app.webview_windows() {
        if let Some(slot) = team::pet_slot(&label) {
            let Ok(entry) = team.runtime(slot) else { continue; };
            pet.set_ignore_cursor_events(false).map_err(|e| e.to_string())?;
            entry.passthrough = false;
        }
    }
    drop(team);
    changed(app);
    Ok(())
}

#[tauri::command]
fn toggle_sleep(app: AppHandle, state: State<TeamState>, slot: u8) -> Result<()> {
    let mut team = state.lock().map_err(|_| "小队状态不可用")?;
    let entry = team.runtime(slot)?;
    entry.sleeping = !entry.sleeping;
    drop(team);
    changed(&app);
    Ok(())
}

#[tauri::command]
fn drag(window: WebviewWindow) -> Result<()> { window.start_dragging().map_err(|e| e.to_string()) }

#[tauri::command]
fn fit_pet(window: WebviewWindow, size: u16) -> Result<u16> {
    if team::pet_slot(window.label()).is_none() || size == 0 { return Err("无效的桌宠尺寸".into()); }
    let Some(monitor) = window.current_monitor().map_err(|e| e.to_string())? else { return Ok(size); };
    let work = monitor.work_area();
    let scale = monitor.scale_factor();
    let (width, height, effective) = pet_dimensions(size, work.size.width, work.size.height, scale);
    let mut pos = window.outer_position().map_err(|e| e.to_string())?;
    pos.x = pos.x.clamp(work.position.x, work.position.x + work.size.width.saturating_sub(width) as i32);
    pos.y = pos.y.clamp(work.position.y, work.position.y + work.size.height.saturating_sub(height) as i32);
    window.set_size(tauri::PhysicalSize::new(width, height)).map_err(|e| e.to_string())?;
    window.set_position(pos).map_err(|e| e.to_string())?;
    Ok(effective)
}

fn pet_dimensions(size: u16, width: u32, height: u32, scale: f64) -> (u32, u32, u16) {
    let available = (f64::from(width) / scale - 24.0).min(f64::from(height) / scale - 128.0).floor();
    let effective = size.min(available.max(1.0) as u16);
    let physical = |logical: u32| (f64::from(logical) * scale).ceil() as u32;
    (width.min(physical((u32::from(effective) + 24).max(200))),
      height.min(physical((u32::from(effective) + 128).max(282))), effective)
}

#[test]
fn pet_window_grows_and_fits_the_monitor() {
    assert_eq!(pet_dimensions(128, 1920, 1080, 1.0), (200, 282, 128));
    assert_eq!(pet_dimensions(400, 1920, 1080, 1.0), (424, 528, 400));
    let (width, height, effective) = pet_dimensions(u16::MAX, 2560, 1440, 1.5);
    assert!(width <= 2560 && height <= 1440 && effective > 144);
}

#[tauri::command]
fn walk_step(app: AppHandle, pet: WebviewWindow, right: bool) -> Result<bool> {
    if !pet.is_visible().map_err(|e| e.to_string())? || window(&app, "settings")?.is_focused().map_err(|e| e.to_string())? {
        return Ok(false);
    }
    let Some(monitor) = pet.current_monitor().map_err(|e| e.to_string())? else { return Ok(false); };
    let area = monitor.work_area();
    let pos = pet.outer_position().map_err(|e| e.to_string())?;
    let width = pet.outer_size().map_err(|e| e.to_string())?.width;
    let start = area.position.x;
    let end = start + area.size.width.saturating_sub(width) as i32;
    let step = (5.0 * monitor.scale_factor()).round() as i32;
    let x = (pos.x + if right { step } else { -step }).clamp(start, end);
    if x == pos.x { return Ok(false); }
    pet.set_position(tauri::PhysicalPosition::new(x, pos.y)).map_err(|e| e.to_string())?;
    Ok(true)
}

fn menu(app: &AppHandle, slot: Option<u8>) -> tauri::Result<Menu<tauri::Wry>> {
    let settings = MenuItem::with_id(app, "settings", "设置与分享", true, None::<&str>)?;
    let (id, label) = slot.map_or(("pass".to_owned(), "恢复小队鼠标交互"), |slot| (format!("pass-{slot}"), "切换这只桌宠的点击穿透"));
    let pass = MenuItem::with_id(app, id, label, true, None::<&str>)?;
    let recall = MenuItem::with_id(app, "recall", "召回小队", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出桌宠", true, None::<&str>)?;
    Menu::with_items(app, &[&settings, &pass, &recall, &quit])
}

#[tauri::command]
fn context_menu(app: AppHandle, window: WebviewWindow) -> Result<()> {
    window.popup_menu(&menu(&app, team::pet_slot(window.label())).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

#[tauri::command]
fn team_report(state: State<Shared>, team_state: State<TeamState>) -> Result<Vec<team::TeamRow>> {
    let desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    let team = team_state.lock().map_err(|_| "小队状态不可用")?;
    Ok(team.rows(&desk.pet))
}

#[tauri::command]
async fn team_add(app: AppHandle, provider: Option<Provider>, name: Option<String>, images: Option<BTreeMap<Pose, String>>) -> Result<()> {
    let handle = app.clone();
    let (slot, name) = tauri::async_runtime::spawn_blocking(move || {
        let pet = prepare_new_pet(Pet::builtin(), images.unwrap_or_default())?;
        handle.state::<TeamState>().lock().map_err(|_| "小队状态不可用")?.add(pet, provider, name)
    }).await.map_err(|error| error.to_string())??;
    if let Err(error) = team::create_window(&app, slot, name, false) {
        report(&app, format!("桌宠已保存。若窗口未显示，请尝试召回：{error}"));
    }
    changed(&app);
    Ok(())
}

#[tauri::command]
async fn team_rename(app: AppHandle, slot: u8, name: String) -> Result<()> {
    let name = team::valid_name(&name)?;
    if slot == 0 {
        let state = app.state::<Shared>();
        let mut desk = state.lock().map_err(|_| "桌宠状态不可用")?;
        let mut next = desk.pet.clone();
        next.config.name = name.clone();
        desk.save_pet(&next)?;
        desk.pet = next;
    } else {
        app.state::<TeamState>().lock().map_err(|_| "小队状态不可用")?.rename(slot, name.clone())?;
    }
    let title_result = app.get_webview_window(&team::window_label(slot)).map_or(Ok(()), |window| window.set_title(&name));
    changed(&app);
    title_result.map_err(|error| format!("名称已保存，窗口标题更新失败：{error}"))
}

#[tauri::command]
async fn team_resize(app: AppHandle, slot: u8, size: u16) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || {
        if slot == 0 {
            let shared = app.state::<Shared>();
            let mut desk = shared.lock().map_err(|_| "桌宠状态不可用")?;
            let mut pet = desk.pet.clone();
            pet.config.size = size;
            desk.save_pet(&pet)?;
            desk.pet = pet;
        } else {
            app.state::<TeamState>().lock().map_err(|_| "小队状态不可用")?.resize(slot, size)?;
        }
        changed(&app);
        Ok(())
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn team_remove(app: AppHandle, team_state: State<TeamState>, slot: u8) -> Result<()> {
    let cleaned = team_state.lock().map_err(|_| "小队状态不可用")?.remove(slot)?;
    let closed = app.get_webview_window(&team::window_label(slot)).map_or(Ok(()), |pet| pet.destroy());
    changed(&app);
    closed.map_err(|_| "桌宠已删除。窗口未能关闭，重启应用即可关闭。")?;
    if !cleaned { return Err("桌宠已从小队删除。本地形象文件暂未清理。".into()); }
    Ok(())
}

#[tauri::command]
fn team_set(app: AppHandle, team_state: State<TeamState>, slot: u8, provider: Option<Provider>, hidden: bool) -> Result<()> {
    let mut team = team_state.lock().map_err(|_| "小队状态不可用")?;
    let old = team.get(slot)?;
    let entry = team::Entry { provider, hidden, ..old };
    if old.hidden != entry.hidden {
        let w = window(&app, &team::window_label(slot))?;
        let change = if entry.hidden { w.hide() } else { w.show() };
        change.map_err(|e| e.to_string())?;
        if let Err(error) = team.update(slot, entry) {
            let _ = if old.hidden { w.hide() } else { w.show() };
            return Err(error);
        }
    } else {
        team.update(slot, entry)?;
    }
    drop(team);
    changed(&app);
    Ok(())
}

#[tauri::command]
fn team_recall(app: AppHandle, team_state: State<TeamState>, slot: u8) -> Result<()> {
    let state = app.state::<Shared>();
    let desk = state.lock().map_err(|_| "桌宠状态不可用")?;
    let team = team_state.lock().map_err(|_| "小队状态不可用")?;
    let old = team.get(slot)?;
    let name = team.image_source(slot, &desk.pet)?.config.name.clone();
    drop(team);
    drop(desk);
    let w = match app.get_webview_window(&team::window_label(slot)) {
        Some(window) => window,
        None => {
            let window = team::create_window(&app, slot, name, old.hidden)?;
            window.set_ignore_cursor_events(old.passthrough).map_err(|e| e.to_string())?;
            window
        }
    };
    team::place(&w, slot)?;
    if old.hidden {
        team_set(app, team_state, slot, old.provider, false)?;
    }
    Ok(())
}

fn recall_all(app: &AppHandle) -> Result<()> {
    for label in app.webview_windows().keys() {
        if let Some(slot) = team::pet_slot(label) {
            team_recall(app.clone(), app.state::<TeamState>(), slot)?;
        }
    }
    Ok(())
}

fn open_argument(app: &AppHandle, args: impl Iterator<Item = PathBuf>, cwd: &Path) {
    let mut args = args.skip(1).collect::<Vec<_>>().into_iter();
    if let Some(link) = args.clone().find_map(|value| {
        value.to_str().filter(|value| value.starts_with("pet://")).map(str::to_owned)
    }) {
        match sharing::link_digest(&link) {
            Ok(hash) => {
                if let Ok(mut desk) = app.state::<Shared>().lock() {
                    desk.expected_hash = Some(hash.clone());
                    desk.pending = None;
                    desk.issue = None;
                }
                let _ = show_settings(app);
                changed(app);
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(error) = pick_local_pack(handle.clone(), Some(hash)).await {
                        report(&handle, error);
                    }
                });
            }
            Err(error) => report(app, error),
        }
    } else if let Some(path) = args.find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("petpack"))) {
        let path = cwd.join(path);
        let app = app.clone();
        if let Ok(mut desk) = app.state::<Shared>().lock() {
            desk.expected_hash = None;
            desk.pending = None;
        }
        let _ = show_settings(&app);
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(e) = load_preview(&app, path, None) { report(&app, e); }
        });
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, cwd| {
            open_argument(app, args.into_iter().map(PathBuf::from), Path::new(&cwd));
        }))
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let mut issues = Vec::new();
            let active = sharing::active_root(&dir).unwrap_or_else(|error| {
                let _ = pack::preserve_bad(&dir.join("active-profile"));
                issues.push(format!("无法读取活动小队，已使用默认目录：{error}"));
                dir.clone()
            });
            let saved = active.join("active.petpack");
            let mut can_save_pet = true;
            let (mut pet, issue) = if saved.exists() {
                match pack::read_limited(&saved).and_then(|b| Pet::parse(&b)) {
                    Ok(p) => (p, None),
                    Err(e) => {
                        can_save_pet = pack::preserve_bad(&saved).is_ok();
                        (Pet::builtin(), Some(format!("读取上次宠物失败，已显示内置形象。{e}。{}",
                            if can_save_pet { "原文件已备份" } else { "原文件保留，暂不能保存主宠" })))
                    }
                }
            } else { (Pet::builtin(), None) };
            issues.extend(issue);
            let preset_applied = dir.join("dafeiyu-preset-v1");
            if env!("SHARE_PET_BUILTIN_NAME") != "小蓝团" && !preset_applied.exists() {
                let update = (|| {
                    if saved.exists() && pet.replace_legacy_builtin()? {
                        pack::save_atomic(&saved, &pet.encode()?)?;
                    }
                    pack::save_atomic(&preset_applied, b"1\n")
                })();
                if let Err(error) = update {
                    issues.push(format!("更新本机预设失败。{error}"));
                }
            }
            let pet_title = pet.config.name.clone();
            let team = Team::recover(active, &mut issues)?;
            let hide_main = team.get(0)?.hidden;
            let additional = team.extra_windows();
            app.manage(Mutex::new(team));
            app.manage(Quota::open(dir.join("quota-settings.json"), app.config().identifier.clone(), &mut issues)?);
            app.manage(Mutex::new(Desk { pet, pending: None,
                issue: (!issues.is_empty()).then(|| issues.join("\n")), saved,
                can_save_pet, app_data: dir, expected_hash: None, wizard: Vec::new(), started_at: Instant::now() }));
            // The webview can invoke snapshot as soon as it starts.
            for mut config in app.config().app.windows.clone() {
                if config.label == "pet" {
                    config.visible = !hide_main;
                    config.title = pet_title.clone();
                }
                WebviewWindowBuilder::from_config(app.handle(), &config)?.build()?;
            }
            for (slot, name, hidden) in additional {
                if let Err(error) = team::create_window(app.handle(), slot, name, hidden) {
                    let state = app.state::<Shared>();
                    let mut desk = state.lock().map_err(|_| "桌宠状态不可用")?;
                    let issue = desk.issue.get_or_insert_with(String::new);
                    issue.push_str(&format!("\n副宠 {slot}：{error}"));
                }
            }
            let tray_menu = menu(app.handle(), None)?;
            TrayIconBuilder::new().icon(app.default_window_icon().unwrap().clone())
                .menu(&tray_menu).tooltip("Share Pet · 设置与召回").build(app)?;
            if app.state::<Shared>().lock().is_ok_and(|desk| desk.issue.is_some()) {
                let _ = show_settings(app.handle());
            }
            open_argument(app.handle(), std::env::args_os().map(PathBuf::from), &std::env::current_dir()?);
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut timer = tokio::time::interval(Duration::from_secs(5));
                timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let mut last_idle_mood = (false, None, [None; 4]);
                loop {
                    timer.tick().await;
                    refresh_quota(&handle, false).await;
                    let on_break = handle.state::<Shared>().lock().is_ok_and(|desk| {
                        resting(desk.started_at.elapsed())
                    });
                    let quota = handle.state::<Quota>();
                    let idle_mood = (on_break, quota.mood(None).0, Provider::ALL.map(|id| quota.mood(Some(id)).0));
                    if idle_mood != last_idle_mood {
                        last_idle_mood = idle_mood;
                        changed(&handle);
                    }
                }
            });
            Ok(())
        })
        .on_menu_event(|app, event| {
            let result = match event.id().as_ref() {
                "settings" => show_settings(app),
                "pass" => restore_interaction(app),
                id if id.starts_with("pass-") => id[5..].parse::<u8>().map_err(|_| "找不到这只宠物".into())
                    .and_then(|slot| toggle_passthrough(app.clone(), app.state::<TeamState>(), slot)),
                "recall" => recall_all(app),
                "quit" => { app.exit(0); Ok(()) }
                _ => Ok(()),
            };
            if let Err(e) = result { report(app, e); }
        })
        .on_window_event(|w, event| {
            if w.label() != "settings" {
                return;
            }
            match event {
                WindowEvent::Focused(focused) => {
                    // Keep focused settings above the always-on-top pet.
                    let _ = w.set_always_on_top(*focused);
                }
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = w.set_always_on_top(false);
                    let _ = w.hide();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![snapshot, settings, drag, fit_pet, walk_step, context_menu, toggle_sleep,
            toggle_passthrough, pick_pack, finish_preview, export_pack, pose_preview, set_pet_image, restore_main_preset,
            quota_report, quota_refresh, quota_connect, quota_disconnect, quota_preferences, pet_activity,
            team_report, team_add, team_remove, team_rename, team_resize, team_set, team_recall, export_team, cancel_share, finish_wizard,
            autostart::autostart_enabled, autostart::set_autostart])
        .run(tauri::generate_context!())
        .expect("无法启动 Share Pet");
}
