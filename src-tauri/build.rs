use std::{env, fs, path::{Path, PathBuf}};

fn main() {
    let file = Path::new("../assets/preset/dafeiyu-front.png");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::copy(file, out.join("builtin-pet.png")).expect("copy built-in pet image");
    println!("cargo:rerun-if-changed=../assets");
    println!("cargo:rustc-env=SHARE_PET_BUILTIN_NAME=Q 版大肥鱼");
    println!("cargo:rustc-env=SHARE_PET_BUILTIN_AUTHOR=DeepSeek 社区共创 · 项目作者使用 GPT 生成");
    tauri_build::build()
}
