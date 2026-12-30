use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use regex::Regex;

use crate::bat_parser::clean_path_str;
use crate::model::ToolchainSummaryVO;

fn re_release_java_ver() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"JAVA_VERSION="([^"]+)""#).unwrap())
}

fn re_dir_java_ver() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)(?:jdk|jre|java)[\-_]?(\d+(?:\.\d+)?)").unwrap())
}

static TOOLCHAIN_CACHE: OnceLock<RwLock<Option<ToolchainSummaryVO>>> = OnceLock::new();

fn tc_cache() -> &'static RwLock<Option<ToolchainSummaryVO>> {
    TOOLCHAIN_CACHE.get_or_init(|| RwLock::new(None))
}

/// 获取本机多语言开发工具链摘要（内存缓存，单次冷扫描 < 3ms）
pub fn detect_toolchains() -> ToolchainSummaryVO {
    if let Ok(guard) = tc_cache().read()
        && let Some(cached) = guard.as_ref()
    {
        return cached.clone();
    }
    refresh_toolchains()
}

/// 强制重新扫描本机 JDK / Maven / Gradle / Node / Go / Rust / Python / .NET 工具链
pub fn refresh_toolchains() -> ToolchainSummaryVO {
    let tc = scan_machine_toolchains();
    if let Ok(mut guard) = tc_cache().write() {
        *guard = Some(tc.clone());
    }
    tc
}

fn scan_machine_toolchains() -> ToolchainSummaryVO {
    let mut tc = ToolchainSummaryVO::default();

    // 1. 多版本 JDK 目录探测
    let mut jdk_roots = vec![
        PathBuf::from(r"D:\Program Files\Java"),
        PathBuf::from(r"C:\Program Files\Java"),
        PathBuf::from(r"D:\Program Files\Eclipse Adoptium"),
        PathBuf::from(r"C:\Program Files\Eclipse Adoptium"),
    ];
    if let Ok(home) = std::env::var("USERPROFILE")
        && !home.is_empty()
    {
        jdk_roots.push(PathBuf::from(home).join(".jdks"));
    }
    if let Ok(env_jh) = std::env::var("JAVA_HOME")
        && !env_jh.trim().is_empty()
    {
        register_jdk_candidate(&mut tc.jdks, Path::new(env_jh.trim()));
    }
    for root in jdk_roots {
        if let Ok(entries) = fs::read_dir(&root) {
            for e in entries.flatten() {
                if e.path().is_dir() {
                    register_jdk_candidate(&mut tc.jdks, &e.path());
                }
            }
        }
    }

    // 2. 单次遍历 PATH 构建 O(1) 可执行文件索引
    let path_idx = build_path_executable_index();
    let appdata = std::env::var("APPDATA").unwrap_or_default();
    let localappdata = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let userprofile = std::env::var("USERPROFILE").unwrap_or_default();
    let cargo_home = std::env::var("CARGO_HOME").unwrap_or_default();
    let maven_home = std::env::var("MAVEN_HOME").unwrap_or_default();
    let gradle_home = std::env::var("GRADLE_HOME").unwrap_or_default();

    tc.maven_bin = find_tool_indexed(
        &path_idx,
        &["mvn.cmd", "mvn.bat", "mvn.exe"],
        &[
            r"D:\Program Files\apache-maven-3.9.6\bin\mvn.cmd".to_owned(),
            Path::new(&maven_home)
                .join("bin")
                .join("mvn.cmd")
                .to_string_lossy()
                .into_owned(),
        ],
    );
    tc.gradle_bin = find_tool_indexed(
        &path_idx,
        &["gradle.bat", "gradle.cmd", "gradle.exe"],
        &[
            r"D:\Program Files\gradle-8.8\bin\gradle.bat".to_owned(),
            Path::new(&gradle_home)
                .join("bin")
                .join("gradle.bat")
                .to_string_lossy()
                .into_owned(),
        ],
    );
    tc.node_bin = find_tool_indexed(
        &path_idx,
        &["node.exe"],
        &[
            r"D:\Program Files\nodejs\node.exe".to_owned(),
            r"C:\Program Files\nodejs\node.exe".to_owned(),
        ],
    );
    tc.npm_bin = find_tool_indexed(
        &path_idx,
        &["npm.cmd", "npm.exe"],
        &[
            r"D:\Program Files\nodejs\node_global\npm.cmd".to_owned(),
            r"D:\Program Files\nodejs\npm.cmd".to_owned(),
            r"C:\Program Files\nodejs\npm.cmd".to_owned(),
        ],
    );
    tc.pnpm_bin = find_tool_indexed(
        &path_idx,
        &["pnpm.cmd", "pnpm.exe"],
        &[
            r"D:\npm-global\pnpm.cmd".to_owned(),
            r"D:\Program Files\nodejs\node_global\pnpm.cmd".to_owned(),
            Path::new(&appdata)
                .join("npm")
                .join("pnpm.cmd")
                .to_string_lossy()
                .into_owned(),
        ],
    );
    tc.yarn_bin = find_tool_indexed(
        &path_idx,
        &["yarn.cmd", "yarn.exe"],
        &[
            r"D:\npm-global\yarn.cmd".to_owned(),
            r"D:\Program Files\nodejs\node_global\yarn.cmd".to_owned(),
            Path::new(&appdata)
                .join("npm")
                .join("yarn.cmd")
                .to_string_lossy()
                .into_owned(),
        ],
    );
    tc.bun_bin = find_tool_indexed(
        &path_idx,
        &["bun.exe", "bun.cmd"],
        &[Path::new(&userprofile)
            .join(".bun")
            .join("bin")
            .join("bun.exe")
            .to_string_lossy()
            .into_owned()],
    );
    tc.go_bin = find_tool_indexed(
        &path_idx,
        &["go.exe"],
        &[
            r"D:\Program Files\Go\bin\go.exe".to_owned(),
            r"C:\Program Files\Go\bin\go.exe".to_owned(),
        ],
    );
    let mut python_fallbacks = Vec::with_capacity(24);
    for ver in ["Python313", "Python312", "Python311", "Python310", "Python39"] {
        python_fallbacks.push(format!(r"D:\Program Files\Python\{ver}\python.exe"));
        python_fallbacks.push(format!(r"C:\Program Files\Python\{ver}\python.exe"));
        python_fallbacks.push(format!(r"C:\{ver}\python.exe"));
        if !localappdata.is_empty() {
            python_fallbacks.push(
                Path::new(&localappdata)
                    .join("Programs")
                    .join("Python")
                    .join(ver)
                    .join("python.exe")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    if !userprofile.is_empty() {
        for conda_dir in ["miniconda3", "anaconda3"] {
            python_fallbacks.push(
                Path::new(&userprofile)
                    .join(conda_dir)
                    .join("python.exe")
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    for extra in [
        r"D:\miniconda3\python.exe",
        r"D:\anaconda3\python.exe",
        r"C:\ProgramData\miniconda3\python.exe",
        r"C:\ProgramData\anaconda3\python.exe",
    ] {
        python_fallbacks.push(extra.to_owned());
    }
    tc.python_bin = find_tool_indexed(&path_idx, &["python.exe", "python3.exe"], &python_fallbacks);

    let mut uv_fallbacks = Vec::new();
    if !tc.python_bin.is_empty()
        && let Some(py_dir) = Path::new(&tc.python_bin).parent()
    {
        uv_fallbacks.push(
            py_dir
                .join("Scripts")
                .join("uv.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    if !cargo_home.is_empty() {
        uv_fallbacks.push(
            Path::new(&cargo_home)
                .join("bin")
                .join("uv.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    if !userprofile.is_empty() {
        uv_fallbacks.push(
            Path::new(&userprofile)
                .join(".local")
                .join("bin")
                .join("uv.exe")
                .to_string_lossy()
                .into_owned(),
        );
        uv_fallbacks.push(
            Path::new(&userprofile)
                .join(".cargo")
                .join("bin")
                .join("uv.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    uv_fallbacks.push(r"D:\Program Files\Python\Python312\Scripts\uv.exe".to_owned());
    tc.uv_bin = find_tool_indexed(&path_idx, &["uv.exe"], &uv_fallbacks);

    let mut poetry_fallbacks = Vec::new();
    if !appdata.is_empty() {
        poetry_fallbacks.push(
            Path::new(&appdata)
                .join("Python")
                .join("Scripts")
                .join("poetry.exe")
                .to_string_lossy()
                .into_owned(),
        );
        poetry_fallbacks.push(
            Path::new(&appdata)
                .join("pypoetry")
                .join("venv")
                .join("Scripts")
                .join("poetry.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    if !tc.python_bin.is_empty()
        && let Some(py_dir) = Path::new(&tc.python_bin).parent()
    {
        poetry_fallbacks.push(
            py_dir
                .join("Scripts")
                .join("poetry.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    if !userprofile.is_empty() {
        poetry_fallbacks.push(
            Path::new(&userprofile)
                .join(".local")
                .join("bin")
                .join("poetry.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    tc.poetry_bin = find_tool_indexed(
        &path_idx,
        &["poetry.exe", "poetry.cmd", "poetry.bat"],
        &poetry_fallbacks,
    );

    let mut cargo_fallbacks = Vec::new();
    let mut rustc_fallbacks = Vec::new();
    if !cargo_home.is_empty() {
        cargo_fallbacks.push(
            Path::new(&cargo_home)
                .join("bin")
                .join("cargo.exe")
                .to_string_lossy()
                .into_owned(),
        );
        rustc_fallbacks.push(
            Path::new(&cargo_home)
                .join("bin")
                .join("rustc.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    if !userprofile.is_empty() {
        cargo_fallbacks.push(
            Path::new(&userprofile)
                .join(".cargo")
                .join("bin")
                .join("cargo.exe")
                .to_string_lossy()
                .into_owned(),
        );
        rustc_fallbacks.push(
            Path::new(&userprofile)
                .join(".cargo")
                .join("bin")
                .join("rustc.exe")
                .to_string_lossy()
                .into_owned(),
        );
    }
    cargo_fallbacks.push(r"D:\Rust\cargo\bin\cargo.exe".to_owned());
    rustc_fallbacks.push(r"D:\Rust\cargo\bin\rustc.exe".to_owned());
    tc.cargo_bin = find_tool_indexed(&path_idx, &["cargo.exe"], &cargo_fallbacks);
    tc.rustc_bin = find_tool_indexed(&path_idx, &["rustc.exe"], &rustc_fallbacks);

    tc.dotnet_bin = find_tool_indexed(
        &path_idx,
        &["dotnet.exe"],
        &[r"C:\Program Files\dotnet\dotnet.exe".to_owned()],
    );

    tc
}

/// 识别 Windows Microsoft Store 的空壳 Python 别名（避免拉起应用商店弹窗）
pub fn is_windows_store_python_alias(path: &str) -> bool {
    let low = path.replace('/', "\\").to_ascii_lowercase();
    if !low.contains(r"\microsoft\windowsapps\") {
        return false;
    }
    let file = low.rsplit('\\').next().unwrap_or("");
    file == "python.exe"
        || file == "python3.exe"
        || (file.starts_with("python3.") && file.ends_with(".exe"))
}

fn build_path_executable_index() -> HashMap<String, String> {
    let mut idx = HashMap::with_capacity(256);
    let Ok(raw_path) = std::env::var("PATH") else {
        return idx;
    };
    let mut seen_dirs = HashSet::new();
    for raw_dir in std::env::split_paths(&raw_path) {
        let dir_str = clean_path_str(&raw_dir);
        if dir_str.is_empty() || dir_str == "." {
            continue;
        }
        if !seen_dirs.insert(dir_str.to_ascii_lowercase()) {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&dir_str) {
            for e in entries.flatten() {
                if e.path().is_dir() {
                    continue;
                }
                let name_low = e.file_name().to_string_lossy().to_ascii_lowercase();
                if name_low.ends_with(".ps1") {
                    continue;
                }
                let full_path = e.path().to_string_lossy().into_owned();
                if is_windows_store_python_alias(&full_path) {
                    continue;
                }
                idx.entry(name_low).or_insert(full_path);
            }
        }
    }
    idx
}

fn find_tool_indexed(
    path_idx: &HashMap<String, String>,
    names: &[&str],
    fallbacks: &[String],
) -> String {
    for &name in names {
        if let Some(hit) = path_idx.get(&name.to_ascii_lowercase())
            && !hit.is_empty()
        {
            return hit.clone();
        }
    }
    for fp in fallbacks {
        if fp.is_empty() {
            continue;
        }
        let p = Path::new(fp);
        if p.is_file() {
            return clean_path_str(p);
        }
    }
    String::new()
}

fn register_jdk_candidate(jdk_map: &mut BTreeMap<String, String>, dir: &Path) {
    if !dir.join("bin").join("java.exe").is_file() {
        return;
    }
    let clean = clean_path_str(dir);
    let mut major = String::new();
    if let Ok(raw) = fs::read_to_string(dir.join("release"))
        && let Some(caps) = re_release_java_ver().captures(&raw)
    {
        major = normalize_java_major(&caps[1]);
    }
    if major.is_empty()
        && let Some(base) = dir.file_name().and_then(|n| n.to_str())
        && let Some(caps) = re_dir_java_ver().captures(base)
    {
        major = normalize_java_major(&caps[1]);
    }
    if !major.is_empty() {
        jdk_map.entry(major).or_insert(clean);
    }
}

pub fn normalize_java_major(raw: &str) -> String {
    let v = raw.trim();
    if v.starts_with("1.8") || v == "8" {
        return "8".to_owned();
    }
    if let Some(dot) = v.find('.') {
        return v[..dot].to_owned();
    }
    v.to_owned()
}

pub fn match_best_jdk_home(java_ver: &str, tc: &ToolchainSummaryVO) -> String {
    let norm = normalize_java_major(java_ver);
    if !norm.is_empty()
        && let Some(matched) = tc.jdks.get(&norm)
    {
        return matched.clone();
    }
    for pref in ["17", "8", "21", "11"] {
        if let Some(matched) = tc.jdks.get(pref) {
            return matched.clone();
        }
    }
    tc.jdks.values().next().cloned().unwrap_or_default()
}

/// 为子进程构造局部隔离的环境变量映射（精准前置项目专属 JDK 与工具链 PATH，零全局污染）
pub fn build_process_env(
    jdk_home: &str,
    overrides: &BTreeMap<String, String>,
    tc: &ToolchainSummaryVO,
) -> Vec<(String, String)> {
    let mut env_map: HashMap<String, String> = HashMap::with_capacity(64);
    let mut orig_keys: HashMap<String, String> = HashMap::with_capacity(64);

    for (k, v) in std::env::vars() {
        let up = k.to_ascii_uppercase();
        orig_keys.insert(up.clone(), k);
        env_map.insert(up, v);
    }

    let mut prepend_paths = Vec::new();
    let mut seen_prepend = HashSet::new();
    if !jdk_home.trim().is_empty() {
        let clean_jdk = clean_path_str(Path::new(jdk_home.trim()));
        env_map.insert("JAVA_HOME".to_owned(), clean_jdk.clone());
        orig_keys.insert("JAVA_HOME".to_owned(), "JAVA_HOME".to_owned());
        let jdk_bin = Path::new(&clean_jdk)
            .join("bin")
            .to_string_lossy()
            .into_owned();
        if seen_prepend.insert(jdk_bin.to_ascii_lowercase()) {
            prepend_paths.push(jdk_bin);
        }
    }

    let mut add_bin_dir = |bin_file: &str| {
        if !bin_file.is_empty()
            && let Some(parent) = Path::new(bin_file).parent()
        {
            let dir = parent.to_string_lossy().into_owned();
            if seen_prepend.insert(dir.to_ascii_lowercase()) {
                prepend_paths.push(dir);
            }
        }
    };

    add_bin_dir(&tc.node_bin);
    add_bin_dir(&tc.pnpm_bin);
    add_bin_dir(&tc.npm_bin);
    add_bin_dir(&tc.yarn_bin);
    add_bin_dir(&tc.bun_bin);
    add_bin_dir(&tc.maven_bin);
    add_bin_dir(&tc.gradle_bin);
    add_bin_dir(&tc.go_bin);
    add_bin_dir(&tc.cargo_bin);
    add_bin_dir(&tc.rustc_bin);
    add_bin_dir(&tc.python_bin);
    add_bin_dir(&tc.uv_bin);
    add_bin_dir(&tc.poetry_bin);
    add_bin_dir(&tc.dotnet_bin);

    let cur_path = env_map.get("PATH").cloned().unwrap_or_default();
    if !prepend_paths.is_empty() {
        env_map.insert(
            "PATH".to_owned(),
            format!("{};{cur_path}", prepend_paths.join(";")),
        );
        orig_keys
            .entry("PATH".to_owned())
            .or_insert_with(|| "Path".to_owned());
    }

    env_map.insert("PYTHONIOENCODING".to_owned(), "utf-8".to_owned());
    orig_keys.insert("PYTHONIOENCODING".to_owned(), "PYTHONIOENCODING".to_owned());
    if !env_map.contains_key("PYTHONUNBUFFERED") {
        env_map.insert("PYTHONUNBUFFERED".to_owned(), "1".to_owned());
        orig_keys.insert("PYTHONUNBUFFERED".to_owned(), "PYTHONUNBUFFERED".to_owned());
    }

    // 无 TTY 环境下防止 pnpm 8~11 触发 ERR_PNPM_ABORTED_REMOVE_MODULES_DIR_NO_TTY
    for (k, v) in [
        ("pnpm_config_ci", "true"),
        ("pnpm_config_frozen_lockfile", "false"),
        ("pnpm_config_confirm_modules_purge", "false"),
        ("npm_config_confirm_modules_purge", "false"),
    ] {
        let up = k.to_ascii_uppercase();
        if !env_map.contains_key(&up) {
            env_map.insert(up.clone(), v.to_owned());
            orig_keys.insert(up, k.to_owned());
        }
    }

    for (k, v) in overrides {
        let clean_k = k.trim();
        if clean_k.is_empty() {
            continue;
        }
        let up = clean_k.to_ascii_uppercase();
        orig_keys.insert(up.clone(), clean_k.to_owned());
        env_map.insert(up, v.clone());
    }

    env_map
        .into_iter()
        .map(|(up, val)| {
            let key = orig_keys.remove(&up).unwrap_or(up);
            (key, val)
        })
        .collect()
}
