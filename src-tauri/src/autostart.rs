use crate::pack::Result;
use std::{ffi::OsString, io::ErrorKind};
use winreg::{enums::{HKEY_CURRENT_USER, KEY_WRITE}, RegKey};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Share Pet";

#[tauri::command]
pub fn autostart_enabled() -> Result<bool> {
    enabled_at(RUN)
}

fn enabled_at(path: &str) -> Result<bool> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let value = user.open_subkey(path).and_then(|key| key.get_value::<OsString, _>(NAME));
    match value {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("无法读取开机自启动：{error}")),
    }
}

#[tauri::command]
pub fn set_autostart(enabled: bool) -> Result<()> {
    set_enabled_at(RUN, enabled)
}

fn set_enabled_at(path: &str, enabled: bool) -> Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let update = (|| {
        if enabled {
            let executable = std::env::current_exe()?;
            let mut command = OsString::from("\"");
            command.push(executable);
            command.push("\"");
            user.create_subkey_with_flags(path, KEY_WRITE)?.0.set_value(NAME, &command)
        } else {
            user.open_subkey_with_flags(path, KEY_WRITE).and_then(|key| key.delete_value(NAME))
        }
    })();
    match update {
        Ok(()) => Ok(()),
        Err(error) if !enabled && error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("无法修改开机自启动：{error}")),
    }
}

#[test]
fn autostart_setting_round_trips_in_an_isolated_registry_key() {
    let path = format!(r"Software\SharePet-Autostart-Test-{}", std::process::id());
    let user = RegKey::predef(HKEY_CURRENT_USER);
    assert!(!enabled_at(&path).unwrap());
    set_enabled_at(&path, true).unwrap();
    assert!(enabled_at(&path).unwrap());
    let key = user.open_subkey(&path).unwrap();
    let command: OsString = key.get_value(NAME).unwrap();
    let mut expected = OsString::from("\"");
    expected.push(std::env::current_exe().unwrap());
    expected.push("\"");
    assert_eq!(command, expected);
    drop(key);
    set_enabled_at(&path, false).unwrap();
    assert!(!enabled_at(&path).unwrap());
    user.delete_subkey(&path).unwrap();
}
