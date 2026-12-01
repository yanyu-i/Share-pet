use std::{env, fs, path::{Path, PathBuf}};

fn main() {
    let local = Path::new("../assets/local/dafeiyu-front.png");
    let release = Path::new("../assets/preset/dafeiyu-front.png");
    let file = if local.is_file() { local } else { release };
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::copy(file, out.join("builtin-pet.png")).expect("copy built-in pet image");
    println!("cargo:rerun-if-changed=../assets");
    println!("cargo:rustc-env=SHARE_PET_BUILTIN_NAME=Q 版大肥鱼");
    println!("cargo:rustc-env=SHARE_PET_BUILTIN_AUTHOR=社区共创");
    tauri_build::build()
}
