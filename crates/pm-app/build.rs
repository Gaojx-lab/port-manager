//! 构建脚本：在 Windows 下自动定位资源编译器：
//! - MSVC 工具链：优先 PATH 及 Windows SDK (`Windows Kits\10\bin\*\<arch>\rc.exe`)
//! - GNU / gnullvm 工具链：优先 PATH 及 `D:\rust-spaces\.tools\llvm-mingw-*` 下的 `windres.exe`
//! 将 `assets/app.ico` 与 `assets/app.manifest` 编译并仅链接进 `port-manager` 主可执行文件（不影响 `cargo test`）。

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn parse_version_key(name: &str) -> Vec<u32> {
    name.split('.')
        .map(|part| part.parse::<u32>().unwrap_or(0))
        .collect()
}

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path_var) = env::var("PATH") {
        for dir in env::split_paths(&path_var) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86") => "x86",
        Ok("aarch64") => "arm64",
        _ => "x64",
    };
    let pf86 = env::var("ProgramFiles(x86)")
        .unwrap_or_else(|_| r"C:\Program Files (x86)".to_owned());
    let kits_bin = Path::new(&pf86).join(r"Windows Kits\10\bin");
    if let Ok(entries) = std::fs::read_dir(&kits_bin) {
        let mut versions: Vec<(Vec<u32>, PathBuf)> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !p.is_dir() {
                    return None;
                }
                let name = p.file_name()?.to_str()?;
                if !name.chars().next()?.is_ascii_digit() {
                    return None;
                }
                Some((parse_version_key(name), p))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, ver_dir) in versions {
            let cand = ver_dir.join(arch).join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let fallback = kits_bin.join(arch).join("rc.exe");
    if fallback.is_file() {
        return Some(fallback);
    }
    None
}

fn find_windres() -> Option<PathBuf> {
    for cand in ["windres.exe", "x86_64-w64-mingw32-windres.exe"] {
        if let Ok(out) = Command::new(cand).arg("--version").output()
            && out.status.success()
        {
            return Some(PathBuf::from(cand));
        }
    }
    let tools_root = Path::new(r"D:\rust-spaces\.tools");
    if let Ok(entries) = std::fs::read_dir(tools_root) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_ascii_lowercase();
            if name.starts_with("llvm-mingw") {
                let wr = e.path().join("bin").join("windres.exe");
                if wr.is_file() {
                    return Some(wr);
                }
            }
        }
    }
    None
}

fn escape_rc_path(p: &Path) -> String {
    p.canonicalize()
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .replace("\\\\?\\", "")
        .replace('\\', "/")
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest_dir.join("..").join("..");
    let ico_path = root.join("assets").join("app.ico");
    let manifest_path = root.join("assets").join("app.manifest");
    println!("cargo:rerun-if-changed={}", ico_path.display());
    println!("cargo:rerun-if-changed={}", manifest_path.display());

    let has_ico = ico_path.is_file();
    let has_manifest = manifest_path.is_file();
    if !has_ico && !has_manifest {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let rc_file = out_dir.join("port_manager.rc");

    let mut script = String::new();
    if has_ico {
        script.push_str(&format!("1 ICON \"{}\"\n", escape_rc_path(&ico_path)));
    }
    if has_manifest {
        script.push_str(&format!("1 24 \"{}\"\n", escape_rc_path(&manifest_path)));
    }
    std::fs::write(&rc_file, script).expect("write .rc file");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        let Some(rc_exe) = find_rc_exe() else {
            println!("cargo:warning=未找到 Windows SDK rc.exe，跳过图标与清单资源嵌入");
            return;
        };
        let res_file = out_dir.join("port_manager.res");
        let status = Command::new(&rc_exe)
            .args(["/nologo", "/fo"])
            .arg(&res_file)
            .arg(&rc_file)
            .status()
            .expect("invoke rc.exe");
        if status.success() && res_file.is_file() {
            if has_manifest {
                println!("cargo:rustc-link-arg-bin=port-manager=/MANIFEST:NO");
            }
            println!("cargo:rustc-link-arg-bin=port-manager={}", res_file.display());
        } else {
            println!("cargo:warning=rc.exe 编译资源失败，跳过嵌入");
        }
        return;
    }

    let Some(windres) = find_windres() else {
        println!("cargo:warning=未找到 windres.exe，跳过图标与清单资源嵌入");
        return;
    };

    let res_obj = out_dir.join("port_manager_res.o");
    let status = Command::new(&windres)
        .args(["-O", "coff", "-i"])
        .arg(&rc_file)
        .arg("-o")
        .arg(&res_obj)
        .status()
        .expect("invoke windres.exe");
    if status.success() && res_obj.is_file() {
        println!("cargo:rustc-link-arg-bin=port-manager={}", res_obj.display());
    } else {
        println!("cargo:warning=windres 编译资源失败，跳过嵌入");
    }
}
