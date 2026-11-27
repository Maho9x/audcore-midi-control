//! 把 assets/icon.ico 作为 Windows 资源编进 exe（文件图标、托盘图标都取自它）。
//! 用便携工具链里的 windres，不需要 MSVC 资源编译器。

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let windres = std::env::var("WINDRES").unwrap_or_else(|_| {
        manifest
            .join("toolchain")
            .join("mingw64")
            .join("bin")
            .join("windres.exe")
            .to_string_lossy()
            .to_string()
    });
    if !PathBuf::from(&windres).exists() {
        println!("cargo:warning=没有找到 windres，跳过图标资源（{windres}）");
        return;
    }

    let obj = out.join("app_icon.o");
    let status = Command::new(&windres)
        .arg("-I")
        .arg(&manifest)
        .arg(manifest.join("app.rc"))
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&obj)
        .status();

    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", obj.display()),
        Ok(s) => println!("cargo:warning=windres 退出码 {s}，跳过图标资源"),
        Err(e) => println!("cargo:warning=windres 无法运行（{e}），跳过图标资源"),
    }
}
