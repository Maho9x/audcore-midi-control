//! 把 app.rc 编进 exe：文件图标、托盘图标（assets/icon.ico）以及版本信息。
//! app.rc 里的版本号来自 Cargo.toml 的 version —— 这里先把它写成 OUT_DIR/version.h，
//! 保证版本号只有一处来源，不会和 Cargo.toml 漂移。
//! 用便携工具链里的 windres，不需要 MSVC 资源编译器。

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    // 1.0.0 -> VERSION_STR "1.0.0" + VERSION_NUM 1,0,0,0
    let version = std::env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let mut nums: Vec<u32> = version
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    nums.resize(4, 0);
    let header = out.join("version.h");
    std::fs::write(
        &header,
        format!(
            "#define APP_VERSION_STR \"{version}\"\n#define APP_VERSION_NUM {},{},{},{}\n",
            nums[0], nums[1], nums[2], nums[3]
        ),
    )
    .expect("write version.h");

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
        println!("cargo:warning=没有找到 windres，跳过图标与版本资源（{windres}）");
        return;
    }

    let obj = out.join("app_icon.o");
    let status = Command::new(&windres)
        .arg("-I")
        .arg(&manifest)
        .arg("-I")
        .arg(&out)
        .arg(manifest.join("app.rc"))
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&obj)
        .status();

    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg={}", obj.display()),
        Ok(s) => println!("cargo:warning=windres 退出码 {s}，跳过图标与版本资源"),
        Err(e) => println!("cargo:warning=windres 无法运行（{e}），跳过图标与版本资源"),
    }
}
