use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let obj_out = out_dir.join("app_icon.o");

    for tool in ["llvm-windres", "x86_64-w64-mingw32-windres", "windres"] {
        if let Ok(status) = Command::new(tool)
            .args(["assets/app.rc", "-O", "coff", "-o"])
            .arg(&obj_out)
            .status()
        {
            if status.success() {
                println!("cargo:rustc-link-arg-bins={}", obj_out.display());
                return;
            }
        }
    }

    let res_out = out_dir.join("app_icon.res");
    if let Ok(status) = Command::new("llvm-rc")
        .args(["/fo"])
        .arg(&res_out)
        .arg("assets/app.rc")
        .status()
    {
        if status.success() {
            println!("cargo:rustc-link-arg-bins={}", res_out.display());
            return;
        }
    }

    println!("cargo:warning=No Windows resource compiler (llvm-windres/windres/llvm-rc) found; .exe icon resource skipped");
}
