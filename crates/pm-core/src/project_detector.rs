use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use quick_xml::Reader;
use quick_xml::events::Event;
use regex::Regex;
use serde::Deserialize;

use crate::bat_parser::clean_path_str;
use crate::config::{AppError, AppResult};
use crate::model::{DetectedCandidateVO, ProjectInspectResultVO, ToolchainSummaryVO};
use crate::toolchain::{detect_toolchains, match_best_jdk_home, normalize_java_major};

fn re_vite_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?m)\b(?:serverPort|port)\s*:\s*(\d{2,5})\b").unwrap())
}
fn re_env_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?m)^\s*(?:PORT|VITE_PORT|VUE_APP_PORT|SERVER_PORT)\s*=\s*(\d{2,5})\s*$")
            .unwrap()
    })
}
fn re_script_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)(?:--port|-p)\s+(\d{2,5})").unwrap())
}
fn re_spring_yaml_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r"(?ms)^server\s*:\s*\r?\n(?:[ \t]+[^\r\n]+\r?\n)*?[ \t]+port\s*:\s*(?:\$\{[^:}]+:)?(\d{2,5})\}?\b",
        )
        .unwrap()
    })
}
fn re_spring_prop_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?m)^\s*server\.port\s*=\s*(?:\$\{[^:}]+:)?(\d{2,5})\}?\s*$").unwrap()
    })
}
fn re_only_allow_pm() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)\bonly-allow\s+(pnpm|npm|yarn|bun)\b").unwrap())
}

/// 扫描任意目录，自动识别前端/后端/多模块微服务/Monorepo 项目候选
pub fn inspect_directory(selected_dir: &str) -> AppResult<ProjectInspectResultVO> {
    let clean_str = clean_path_str(Path::new(selected_dir.trim()));
    let clean_dir = PathBuf::from(&clean_str);
    if !clean_dir.is_dir() {
        return Err(AppError::validation(format!(
            "目标项目文件夹不存在: {clean_str}"
        )));
    }
    let tc = detect_toolchains();
    let mut candidates = scan_dir_candidates(&clean_dir, &tc, true);
    for c in &mut candidates {
        c.root_dir = clean_str.clone();
        if c.sub_module.is_empty() {
            let wd = clean_path_str(Path::new(&c.work_dir));
            if !wd.eq_ignore_ascii_case(&clean_str)
                && let Ok(rel) = Path::new(&wd).strip_prefix(&clean_dir)
            {
                let rel_s = rel.to_string_lossy().replace('\\', "/");
                if !rel_s.is_empty() && rel_s != "." {
                    c.sub_module = rel_s;
                }
            }
        }
    }
    Ok(ProjectInspectResultVO {
        selected_dir: clean_str,
        is_multi_module: candidates.len() > 1,
        candidates,
        toolchains: tc,
    })
}

fn scan_dir_candidates(
    dir: &Path,
    tc: &ToolchainSummaryVO,
    allow_sub_scan: bool,
) -> Vec<DetectedCandidateVO> {
    let mut out = Vec::new();

    if dir.join("package.json").is_file()
        && let Some(cand) = detect_node_project(dir, tc)
    {
        out.push(cand);
    }
    if dir.join("pom.xml").is_file() {
        out.extend(detect_maven_project(dir, tc));
    } else if dir.join("build.gradle").is_file() || dir.join("build.gradle.kts").is_file() {
        out.push(detect_gradle_project(dir, tc));
    }
    if dir.join("go.mod").is_file() {
        out.extend(detect_go_project(dir));
    }
    if out.is_empty()
        && let Some(cand) = detect_python_project(dir)
    {
        out.push(cand);
    }
    if out.is_empty()
        && let Some(cand) = detect_dotnet_project(dir)
    {
        out.push(cand);
    }

    if allow_sub_scan && let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let sub_dir = e.path();
            if !sub_dir.is_dir() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let low = name.to_ascii_lowercase();
            if low.starts_with('.')
                || matches!(
                    low.as_str(),
                    "node_modules" | "target" | "dist" | "vendor" | "packages" | "docs" | "ci"
                )
            {
                continue;
            }

            if matches!(
                low.as_str(),
                "apps" | "services" | "clients" | "servers" | "projects"
            ) {
                if let Ok(app_entries) = fs::read_dir(&sub_dir) {
                    for ae in app_entries.flatten() {
                        let app_dir = ae.path();
                        let aname = ae.file_name().to_string_lossy().into_owned();
                        if !app_dir.is_dir() || aname.starts_with('.') || aname == "node_modules" {
                            continue;
                        }
                        for mut ac in scan_dir_candidates(&app_dir, tc, false) {
                            if ac.sub_module.is_empty() {
                                ac.sub_module = format!("{name}/{aname}");
                            }
                            ac.root_dir = clean_path_str(dir);
                            if !contains_work_dir(&out, &ac.work_dir, &ac.sub_module) {
                                out.push(ac);
                            }
                        }
                    }
                }
                continue;
            }

            let typical_fs = matches!(
                low.as_str(),
                "frontend"
                    | "front"
                    | "web"
                    | "ui"
                    | "admin"
                    | "client"
                    | "backend"
                    | "server"
                    | "service"
                    | "api"
            );
            if !out.is_empty() && !typical_fs {
                continue;
            }
            for sc in scan_dir_candidates(&sub_dir, tc, false) {
                if !contains_work_dir(&out, &sc.work_dir, &sc.sub_module) {
                    out.push(sc);
                }
            }
        }
    }

    out
}

fn contains_work_dir(list: &[DetectedCandidateVO], work_dir: &str, sub_mod: &str) -> bool {
    let w = clean_path_str(Path::new(work_dir));
    list.iter()
        .any(|it| clean_path_str(Path::new(&it.work_dir)).eq_ignore_ascii_case(&w) && it.sub_module == sub_mod)
}

// ==================== 1. Node.js / 前端识别 ====================

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PackageJsonModel {
    pub name: String,
    pub description: String,
    #[serde(rename = "packageManager")]
    pub package_manager: String,
    pub workspaces: Option<serde_json::Value>,
    pub scripts: BTreeMap<String, String>,
    pub dependencies: BTreeMap<String, String>,
    #[serde(rename = "devDependencies")]
    pub dev_dependencies: BTreeMap<String, String>,
}

fn detect_node_project(dir: &Path, tc: &ToolchainSummaryVO) -> Option<DetectedCandidateVO> {
    let raw = fs::read(dir.join("package.json")).ok()?;
    let pkg: PackageJsonModel = serde_json::from_slice(&raw).ok()?;
    if pkg.scripts.is_empty() {
        return None;
    }

    let has_dep = |k: &str| pkg.dependencies.contains_key(k) || pkg.dev_dependencies.contains_key(k);
    let (category, framework) = if has_dep("@nestjs/core") {
        ("backend", "NestJS")
    } else if has_dep("next") {
        ("frontend", "Next.js (React)")
    } else if has_dep("nuxt") {
        ("frontend", "Nuxt (Vue)")
    } else if has_dep("vike") && has_dep("vue") {
        ("frontend", "Vue 3 + Vike (SSR)")
    } else if has_dep("vike") {
        ("frontend", "Vike (SSR)")
    } else if has_dep("vue") && has_dep("vite") {
        ("frontend", "Vue 3 + Vite")
    } else if has_dep("vue") && has_dep("@vue/cli-service") {
        ("frontend", "Vue CLI")
    } else if has_dep("vue") {
        ("frontend", "Vue.js")
    } else if has_dep("react") && has_dep("vite") {
        ("frontend", "React + Vite")
    } else if has_dep("react") {
        ("frontend", "React")
    } else if has_dep("svelte") {
        ("frontend", "Svelte")
    } else if has_dep("@angular/core") {
        ("frontend", "Angular")
    } else if has_dep("express") || has_dep("koa") || has_dep("fastify") {
        ("backend", "Node.js Web Server")
    } else if has_dep("vite") {
        ("frontend", "Vite Frontend")
    } else {
        ("frontend", "Node.js")
    };

    let pm = detect_node_package_manager(dir, &pkg, tc);
    let script_order = ["dev", "serve", "start:dev", "dev:web", "dev:h5", "start", "preview"];
    let mut chosen = "";
    for s in script_order {
        if let Some(raw_cmd) = pkg.scripts.get(s) {
            let low = raw_cmd.trim().to_ascii_lowercase();
            if !low.is_empty() && !low.contains("no test specified") {
                chosen = s;
                break;
            }
        }
    }
    if chosen.is_empty() {
        return None;
    }

    let mut available: Vec<String> = pkg
        .scripts
        .keys()
        .filter(|k| {
            let kl = k.to_ascii_lowercase();
            kl != "test" && kl != "typecheck" && kl != "lint" && !kl.starts_with("lint:")
        })
        .map(|k| format!("{pm} run {k}"))
        .collect();
    let default_cmd = format!("{pm} run {chosen}");
    if available.is_empty() {
        available.push(default_cmd.clone());
    }

    let ports = infer_frontend_ports(
        dir,
        pkg.scripts.get(chosen).map(|s| s.as_str()).unwrap_or(""),
        has_dep("vite") || has_dep("vike"),
        has_dep("next"),
    );

    let clean = clean_path_str(dir);
    let proj_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("node-app")
        .to_owned();

    Some(DetectedCandidateVO {
        name: proj_name,
        description: pkg.description.trim().to_owned(),
        root_dir: clean.clone(),
        work_dir: clean,
        sub_module: String::new(),
        category: category.to_owned(),
        language: "Node.js / TypeScript".to_owned(),
        framework: framework.to_owned(),
        package_manager: pm.clone(),
        java_version: String::new(),
        matched_jdk_home: String::new(),
        available_scripts: available,
        default_command: default_cmd,
        install_command: format!("{pm} install"),
        deps_installed: has_ancestor_node_modules(dir, 2),
        inferred_ports: ports,
    })
}

pub fn detect_node_package_manager_for_dir(dir: &Path, tc: &ToolchainSummaryVO) -> String {
    let pkg = fs::read(dir.join("package.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<PackageJsonModel>(&b).ok())
        .unwrap_or_default();
    detect_node_package_manager(dir, &pkg, tc)
}

/// 五级证据链精准判定前端包管理器（npm / pnpm / yarn / bun）
pub fn detect_node_package_manager(
    dir: &Path,
    pkg: &PackageJsonModel,
    tc: &ToolchainSummaryVO,
) -> String {
    // 1. package.json 显式约束
    let pm_field = pkg.package_manager.trim().to_ascii_lowercase();
    for name in ["pnpm", "npm", "yarn", "bun"] {
        if (pm_field.starts_with(&format!("{name}@")) || pm_field == name)
            && (is_node_pm_available(name, tc) || name == "npm")
        {
            return name.to_owned();
        }
    }
    if let Some(pre) = pkg.scripts.get("preinstall")
        && let Some(caps) = re_only_allow_pm().captures(pre)
    {
        let target = caps[1].to_ascii_lowercase();
        if is_node_pm_available(&target, tc) || target == "npm" {
            return target;
        }
    }
    if has_workspace_protocol(pkg) {
        if (has_ancestor_file(dir, 2, "pnpm-workspace.yaml")
            || has_ancestor_file(dir, 2, "pnpm-lock.yaml"))
            && is_node_pm_available("pnpm", tc)
        {
            return "pnpm".to_owned();
        }
        if has_ancestor_file(dir, 2, "yarn.lock") && is_node_pm_available("yarn", tc) {
            return "yarn".to_owned();
        }
        return "pnpm".to_owned();
    }

    // 2. 当前项目 node_modules 实际安装元数据
    if let Some(pm) = detect_installed_nm_pm(&dir.join("node_modules"), tc) {
        return pm;
    }
    // 3. 当前目录自身锁文件
    if let Some(pm) = detect_dir_lockfile_pm(dir, tc) {
        return pm;
    }
    // 4. 向上最多 2 层识别真实 Monorepo Workspace 根
    let mut cur = dir.to_path_buf();
    for _ in 0..2 {
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.to_string_lossy().len() <= 3 {
            break;
        }
        cur = parent.to_path_buf();
        if !is_workspace_root_dir(&cur) {
            continue;
        }
        if let Some(pm) = detect_installed_nm_pm(&cur.join("node_modules"), tc) {
            return pm;
        }
        if let Some(pm) = detect_dir_lockfile_pm(&cur, tc) {
            return pm;
        }
        if cur.join("pnpm-workspace.yaml").is_file() && is_node_pm_available("pnpm", tc) {
            return "pnpm".to_owned();
        }
    }

    // 5. 默认兜底
    if !is_node_pm_available("npm", tc) && is_node_pm_available("pnpm", tc) {
        return "pnpm".to_owned();
    }
    "npm".to_owned()
}

pub fn has_explicit_node_pm_signal(dir: &Path, tc: &ToolchainSummaryVO) -> bool {
    if let Ok(raw) = fs::read(dir.join("package.json"))
        && let Ok(pkg) = serde_json::from_slice::<PackageJsonModel>(&raw)
    {
        if !pkg.package_manager.trim().is_empty() || has_workspace_protocol(&pkg) {
            return true;
        }
        if pkg
            .scripts
            .get("preinstall")
            .is_some_and(|pre| re_only_allow_pm().is_match(pre))
        {
            return true;
        }
    }
    if detect_installed_nm_pm(&dir.join("node_modules"), tc).is_some()
        || detect_dir_lockfile_pm(dir, tc).is_some()
    {
        return true;
    }
    let mut cur = dir.to_path_buf();
    for _ in 0..2 {
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.to_string_lossy().len() <= 3 {
            break;
        }
        cur = parent.to_path_buf();
        if is_workspace_root_dir(&cur) {
            return true;
        }
    }
    false
}

fn is_node_pm_available(pm: &str, tc: &ToolchainSummaryVO) -> bool {
    let has_any = !tc.npm_bin.is_empty()
        || !tc.pnpm_bin.is_empty()
        || !tc.yarn_bin.is_empty()
        || !tc.node_bin.is_empty();
    if !has_any {
        return true;
    }
    match pm {
        "npm" => !tc.npm_bin.is_empty() || !tc.node_bin.is_empty(),
        "pnpm" => !tc.pnpm_bin.is_empty(),
        "yarn" => !tc.yarn_bin.is_empty(),
        "bun" => !tc.bun_bin.is_empty(),
        _ => false,
    }
}

fn has_workspace_protocol(pkg: &PackageJsonModel) -> bool {
    pkg.dependencies
        .values()
        .chain(pkg.dev_dependencies.values())
        .any(|v| v.trim().starts_with("workspace:"))
}

fn has_ancestor_file(dir: &Path, max_up: usize, file_name: &str) -> bool {
    let mut cur = dir.to_path_buf();
    for _ in 0..=max_up {
        if cur.to_string_lossy().len() <= 3 {
            break;
        }
        if cur.join(file_name).is_file() {
            return true;
        }
        let Some(p) = cur.parent() else {
            break;
        };
        cur = p.to_path_buf();
    }
    false
}

fn has_ancestor_node_modules(dir: &Path, max_up: usize) -> bool {
    let mut cur = dir.to_path_buf();
    for _ in 0..=max_up {
        if cur.to_string_lossy().len() <= 3 {
            break;
        }
        if cur.join("node_modules").is_dir() {
            return true;
        }
        let Some(p) = cur.parent() else {
            break;
        };
        cur = p.to_path_buf();
    }
    false
}

fn is_workspace_root_dir(dir: &Path) -> bool {
    if dir.join("pnpm-workspace.yaml").is_file() {
        return true;
    }
    fs::read(dir.join("package.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<PackageJsonModel>(&b).ok())
        .is_some_and(|p| p.workspaces.is_some())
}

fn detect_installed_nm_pm(nm_dir: &Path, tc: &ToolchainSummaryVO) -> Option<String> {
    if !nm_dir.is_dir() {
        return None;
    }
    let probes = [
        ("npm", ".package-lock.json", false),
        ("pnpm", ".modules.yaml", false),
        ("pnpm", ".pnpm", true),
        ("yarn", ".yarn-integrity", false),
        ("bun", ".bun", true),
    ];
    let mut best: HashMap<&str, SystemTime> = HashMap::new();
    for (pm, rel, want_dir) in probes {
        if !is_node_pm_available(pm, tc) {
            continue;
        }
        let p = nm_dir.join(rel);
        let Ok(meta) = fs::metadata(&p) else {
            continue;
        };
        if meta.is_dir() != want_dir {
            continue;
        }
        let mt = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        best.entry(pm)
            .and_modify(|prev| {
                if mt > *prev {
                    *prev = mt;
                }
            })
            .or_insert(mt);
    }
    pick_best_pm_hit(best, nm_dir)
}

fn detect_dir_lockfile_pm(dir: &Path, tc: &ToolchainSummaryVO) -> Option<String> {
    let probes = [
        ("npm", "package-lock.json"),
        ("npm", "npm-shrinkwrap.json"),
        ("pnpm", "pnpm-lock.yaml"),
        ("yarn", "yarn.lock"),
        ("bun", "bun.lockb"),
        ("bun", "bun.lock"),
    ];
    let mut best: HashMap<&str, SystemTime> = HashMap::new();
    for (pm, file) in probes {
        if !is_node_pm_available(pm, tc) {
            continue;
        }
        let Ok(meta) = fs::metadata(dir.join(file)) else {
            continue;
        };
        if meta.is_dir() || meta.len() == 0 {
            continue;
        }
        let mt = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        best.entry(pm)
            .and_modify(|prev| {
                if mt > *prev {
                    *prev = mt;
                }
            })
            .or_insert(mt);
    }
    pick_best_pm_hit(best, dir)
}

fn pick_best_pm_hit(best: HashMap<&str, SystemTime>, ctx_dir: &Path) -> Option<String> {
    if best.is_empty() {
        return None;
    }
    let mut hits: Vec<(&str, SystemTime)> = best.into_iter().collect();
    if hits.len() == 1 {
        return Some(hits[0].0.to_owned());
    }
    hits.sort_by(|a, b| b.1.cmp(&a.1));
    if let Ok(diff) = hits[0].1.duration_since(hits[1].1)
        && diff > Duration::from_secs(2)
    {
        return Some(hits[0].0.to_owned());
    }
    let top_t = hits[0].1;
    let near: HashSet<&str> = hits
        .iter()
        .filter(|(_, t)| top_t.duration_since(*t).unwrap_or_default() <= Duration::from_secs(2))
        .map(|(pm, _)| *pm)
        .collect();
    if near.contains("pnpm") && ctx_dir.join("pnpm-workspace.yaml").is_file() {
        return Some("pnpm".to_owned());
    }
    for pref in ["npm", "pnpm", "yarn", "bun"] {
        if near.contains(pref) {
            return Some(pref.to_owned());
        }
    }
    Some(hits[0].0.to_owned())
}

fn infer_frontend_ports(dir: &Path, dev_script: &str, is_vite: bool, is_next: bool) -> Vec<u16> {
    if let Some(caps) = re_script_port().captures(dev_script)
        && let Ok(p) = caps[1].parse::<u16>()
        && p > 0
    {
        return vec![p];
    }
    for cf in [
        "vite.config.ts",
        "vite.config.js",
        "vite.config.mts",
        "vue.config.js",
        "nuxt.config.ts",
    ] {
        if let Ok(raw) = fs::read_to_string(dir.join(cf))
            && let Some(caps) = re_vite_port().captures(&raw)
            && let Ok(p) = caps[1].parse::<u16>()
            && p > 0
        {
            return vec![p];
        }
    }
    for ef in [
        ".env.development.local",
        ".env.development",
        ".env.local",
        ".env",
    ] {
        if let Ok(raw) = fs::read_to_string(dir.join(ef))
            && let Some(caps) = re_env_port().captures(&raw)
            && let Ok(p) = caps[1].parse::<u16>()
            && p > 0
        {
            return vec![p];
        }
    }
    if is_vite {
        return vec![5173];
    }
    if is_next {
        return vec![3000];
    }
    Vec::new()
}

// ==================== 2. Java Maven / Gradle 识别 ====================

#[derive(Debug, Default)]
pub struct PomInfo {
    pub group_id: String,
    pub artifact_id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub packaging: String,
    pub parent_group_id: String,
    pub parent_artifact_id: String,
    pub parent_version: String,
    pub parent_relative_path: String,
    pub modules: Vec<String>,
    pub properties: BTreeMap<String, String>,
    pub dependencies: Vec<PomDependency>,
}

#[derive(Debug, Default, Clone)]
pub struct PomDependency {
    pub artifact_id: String,
    pub scope: String,
    pub system_path: String,
}

/// 轻量 XML 流式解析器提取 `pom.xml` 关键元数据（免疫特殊命名空间与注释）
pub fn parse_pom_file(pom_path: &Path) -> Option<(PomInfo, String)> {
    let raw = fs::read_to_string(pom_path).ok()?;
    let mut reader = Reader::from_str(&raw);
    let mut info = PomInfo::default();
    let mut path: Vec<String> = Vec::new();
    let mut cur_dep: Option<PomDependency> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if path.len() == 2 && path[0] == "project" && path[1] == "dependencies" && tag == "dependency" {
                    cur_dep = Some(PomDependency::default());
                }
                path.push(tag);
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if tag == "dependency"
                    && path.len() == 3
                    && path[1] == "dependencies"
                    && let Some(dep) = cur_dep.take()
                {
                    info.dependencies.push(dep);
                }
                path.pop();
            }
            Ok(Event::Text(e)) => {
                let raw_txt = std::str::from_utf8(e.as_ref()).unwrap_or("");
                let val = quick_xml::escape::unescape(raw_txt)
                    .map(|c| c.trim().to_owned())
                    .unwrap_or_else(|_| raw_txt.trim().to_owned());
                if val.is_empty() {
                    continue;
                }
                match path.as_slice() {
                    [p0, p1] if p0 == "project" => match p1.as_str() {
                        "groupId" => info.group_id = val,
                        "artifactId" => info.artifact_id = val,
                        "version" => info.version = val,
                        "name" => info.name = val,
                        "description" => info.description = val,
                        "packaging" => info.packaging = val,
                        _ => {}
                    },
                    [p0, p1, p2] if p0 == "project" && p1 == "parent" => match p2.as_str() {
                        "groupId" => info.parent_group_id = val,
                        "artifactId" => info.parent_artifact_id = val,
                        "version" => info.parent_version = val,
                        "relativePath" => info.parent_relative_path = val,
                        _ => {}
                    },
                    [p0, p1, p2] if p0 == "project" && p1 == "modules" && p2 == "module" => {
                        info.modules.push(val);
                    }
                    [p0, p1, p2] if p0 == "project" && p1 == "properties" => {
                        info.properties.insert(p2.clone(), val);
                    }
                    [p0, p1, p2, p3]
                        if p0 == "project" && p1 == "dependencies" && p2 == "dependency" =>
                    {
                        if let Some(dep) = cur_dep.as_mut() {
                            match p3.as_str() {
                                "artifactId" => dep.artifact_id = val,
                                "scope" => dep.scope = val,
                                "systemPath" => dep.system_path = val,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    Some((info, raw))
}

fn pom_java_ver(pom: &PomInfo) -> String {
    let raw = pom
        .properties
        .get("java.version")
        .or_else(|| pom.properties.get("maven.compiler.source"))
        .map(|s| s.as_str())
        .unwrap_or("");
    normalize_java_major(raw)
}

fn detect_maven_project(root_dir: &Path, tc: &ToolchainSummaryVO) -> Vec<DetectedCandidateVO> {
    let Some((pom, raw)) = parse_pom_file(&root_dir.join("pom.xml")) else {
        return Vec::new();
    };
    let java_ver = pom_java_ver(&pom);
    let matched_jdk = match_best_jdk_home(&java_ver, tc);

    if pom.packaging.eq_ignore_ascii_case("pom") && !pom.modules.is_empty() {
        let mut runnable = Vec::new();
        collect_maven_runnable_modules(root_dir, root_dir, "", &java_ver, &matched_jdk, tc, &mut runnable);
        return runnable;
    }

    if !is_runnable_java_module(root_dir, &raw) {
        return Vec::new();
    }
    vec![build_maven_module_candidate(
        root_dir,
        root_dir,
        "",
        &pom,
        &java_ver,
        &matched_jdk,
    )]
}

fn collect_maven_runnable_modules(
    top_root: &Path,
    cur_dir: &Path,
    rel_prefix: &str,
    inherited_java: &str,
    inherited_jdk: &str,
    tc: &ToolchainSummaryVO,
    out: &mut Vec<DetectedCandidateVO>,
) {
    let Some((pom, _)) = parse_pom_file(&cur_dir.join("pom.xml")) else {
        return;
    };
    let own_java = pom_java_ver(&pom);
    let java_ver = if own_java.is_empty() {
        inherited_java.to_owned()
    } else {
        own_java
    };
    let jdk_home = if java_ver != inherited_java {
        match_best_jdk_home(&java_ver, tc)
    } else {
        inherited_jdk.to_owned()
    };

    for m in &pom.modules {
        let m_trim = m.trim();
        if m_trim.is_empty() {
            continue;
        }
        let mod_dir = cur_dir.join(m_trim);
        let rel_mod = if rel_prefix.is_empty() {
            m_trim.replace('\\', "/")
        } else {
            format!("{rel_prefix}/{}", m_trim.replace('\\', "/"))
        };
        let Some((sub_pom, sub_raw)) = parse_pom_file(&mod_dir.join("pom.xml")) else {
            continue;
        };
        if sub_pom.packaging.eq_ignore_ascii_case("pom") && !sub_pom.modules.is_empty() {
            collect_maven_runnable_modules(top_root, &mod_dir, &rel_mod, &java_ver, &jdk_home, tc, out);
            continue;
        }
        if is_runnable_java_module(&mod_dir, &sub_raw) {
            let sj = pom_java_ver(&sub_pom);
            let eff_j = if sj.is_empty() { java_ver.clone() } else { sj };
            let eff_jdk = if eff_j != java_ver {
                match_best_jdk_home(&eff_j, tc)
            } else {
                jdk_home.clone()
            };
            out.push(build_maven_module_candidate(
                top_root, &mod_dir, &rel_mod, &sub_pom, &eff_j, &eff_jdk,
            ));
        }
    }
}

fn build_maven_module_candidate(
    top_root: &Path,
    mod_dir: &Path,
    rel_mod: &str,
    pom: &PomInfo,
    java_ver: &str,
    matched_jdk: &str,
) -> DetectedCandidateVO {
    let ports = extract_spring_ports(mod_dir);
    let built_jar = find_runnable_jar(&mod_dir.join("target"));
    let (exec_wd, install_cmd, mvn_cmd) = if !rel_mod.is_empty() {
        let inst = format!(
            "mvn -pl {rel_mod} -am install -Dmaven.test.skip=true -Dspring-boot.repackage.skip=true"
        );
        let run = format!("{inst} && mvn -pl {rel_mod} spring-boot:run");
        (top_root.to_path_buf(), inst, run)
    } else {
        (
            mod_dir.to_path_buf(),
            "mvn test-compile -DskipTests".to_owned(),
            "mvn spring-boot:run".to_owned(),
        )
    };

    let mut options = vec![mvn_cmd.clone()];
    if let Some(jar) = built_jar {
        let rel_jar = jar
            .strip_prefix(&exec_wd)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| jar.to_string_lossy().into_owned());
        options.push(format!("java -jar \"{rel_jar}\""));
    }

    let mut fw = if pom.parent_artifact_id == "spring-boot-starter-parent" && !pom.parent_version.is_empty() {
        format!("Spring Boot {}", pom.parent_version)
    } else if !rel_mod.is_empty() {
        "Spring Boot 微服务模块".to_owned()
    } else {
        "Spring Boot (Maven)".to_owned()
    };
    if !java_ver.is_empty() {
        fw.push_str(&format!(" · JDK {java_ver}"));
    }

    let desc = if !pom.description.is_empty() {
        pom.description.clone()
    } else {
        pom.name.clone()
    };

    DetectedCandidateVO {
        name: mod_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("java-service")
            .to_owned(),
        description: desc,
        root_dir: clean_path_str(top_root),
        work_dir: clean_path_str(&exec_wd),
        sub_module: rel_mod.to_owned(),
        category: "backend".to_owned(),
        language: "Java".to_owned(),
        framework: fw,
        package_manager: "maven".to_owned(),
        java_version: java_ver.to_owned(),
        matched_jdk_home: matched_jdk.to_owned(),
        available_scripts: options,
        default_command: mvn_cmd,
        install_command: install_cmd,
        deps_installed: true,
        inferred_ports: ports,
    }
}

fn is_runnable_java_module(mod_dir: &Path, pom_raw: &str) -> bool {
    let res = mod_dir.join("src").join("main").join("resources");
    for cfg in [
        "application.yml",
        "application.yaml",
        "application.properties",
        "bootstrap.yml",
        "bootstrap.yaml",
        "application-dev.yml",
    ] {
        if res.join(cfg).is_file() {
            return true;
        }
    }
    pom_raw.contains("spring-boot-maven-plugin") || find_runnable_jar(&mod_dir.join("target")).is_some()
}

fn extract_spring_ports(mod_dir: &Path) -> Vec<u16> {
    let res = mod_dir.join("src").join("main").join("resources");
    for f in [
        "application-dev.yml",
        "application-dev.yaml",
        "application-local.yml",
        "application.yml",
        "application.yaml",
        "bootstrap.yml",
        "bootstrap.yaml",
        "application.properties",
        "application-dev.properties",
    ] {
        let Ok(txt) = fs::read_to_string(res.join(f)) else {
            continue;
        };
        let re = if f.ends_with(".properties") {
            re_spring_prop_port()
        } else {
            re_spring_yaml_port()
        };
        if let Some(caps) = re.captures(&txt)
            && let Ok(p) = caps[1].parse::<u16>()
            && p > 0
        {
            return vec![p];
        }
    }
    Vec::new()
}

pub fn find_runnable_jar(target_dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(target_dir).ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            continue;
        }
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        if !n.ends_with(".jar")
            || n.ends_with("-sources.jar")
            || n.ends_with("-javadoc.jar")
            || n.contains("original")
        {
            continue;
        }
        if let Ok(meta) = e.metadata()
            && meta.len() > 3 * 1024 * 1024
        {
            return Some(p);
        }
    }
    None
}

fn detect_gradle_project(dir: &Path, tc: &ToolchainSummaryVO) -> DetectedCandidateVO {
    let cmd = if dir.join("gradlew.bat").is_file() {
        r".\gradlew.bat bootRun".to_owned()
    } else {
        "gradle bootRun".to_owned()
    };
    let clean = clean_path_str(dir);
    DetectedCandidateVO {
        name: dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("gradle-app")
            .to_owned(),
        description: String::new(),
        root_dir: clean.clone(),
        work_dir: clean,
        sub_module: String::new(),
        category: "backend".to_owned(),
        language: "Java".to_owned(),
        framework: "Spring Boot (Gradle)".to_owned(),
        package_manager: "gradle".to_owned(),
        java_version: "17".to_owned(),
        matched_jdk_home: match_best_jdk_home("17", tc),
        available_scripts: vec![cmd.clone()],
        default_command: cmd,
        install_command: String::new(),
        deps_installed: true,
        inferred_ports: extract_spring_ports(dir),
    }
}

// ==================== 3. Go / Python / .NET 识别 ====================

fn detect_go_project(dir: &Path) -> Vec<DetectedCandidateVO> {
    let mut out = Vec::new();
    let clean = clean_path_str(dir);
    let base = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("go-service")
        .to_owned();

    if dir.join("main.go").is_file() {
        out.push(DetectedCandidateVO {
            name: base.clone(),
            description: String::new(),
            root_dir: clean.clone(),
            work_dir: clean.clone(),
            sub_module: String::new(),
            category: "backend".to_owned(),
            language: "Go".to_owned(),
            framework: "Go Module".to_owned(),
            package_manager: "go".to_owned(),
            java_version: String::new(),
            matched_jdk_home: String::new(),
            available_scripts: vec!["go run .".to_owned()],
            default_command: "go run .".to_owned(),
            install_command: String::new(),
            deps_installed: true,
            inferred_ports: Vec::new(),
        });
    }

    if let Ok(entries) = fs::read_dir(dir.join("cmd")) {
        for e in entries.flatten() {
            if e.path().is_dir() && e.path().join("main.go").is_file() {
                let cname = e.file_name().to_string_lossy().into_owned();
                let run_cmd = format!("go run ./cmd/{cname}");
                out.push(DetectedCandidateVO {
                    name: format!("{base} ({cname})"),
                    description: String::new(),
                    root_dir: clean.clone(),
                    work_dir: clean.clone(),
                    sub_module: format!("cmd/{cname}"),
                    category: "backend".to_owned(),
                    language: "Go".to_owned(),
                    framework: "Go Service".to_owned(),
                    package_manager: "go".to_owned(),
                    java_version: String::new(),
                    matched_jdk_home: String::new(),
                    available_scripts: vec![run_cmd.clone()],
                    default_command: run_cmd,
                    install_command: String::new(),
                    deps_installed: true,
                    inferred_ports: Vec::new(),
                });
            }
        }
    }
    out
}

fn detect_python_project(dir: &Path) -> Option<DetectedCandidateVO> {
    let has_meta = ["pyproject.toml", "requirements.txt", "manage.py", "run.py", "main.py", "app.py"]
        .iter()
        .any(|f| dir.join(f).is_file());
    if !has_meta {
        return None;
    }

    let mut py_cmd = "python".to_owned();
    for venv_rel in [r".venv\Scripts\python.exe", r"venv\Scripts\python.exe", r"env\Scripts\python.exe"] {
        let vp = dir.join(venv_rel);
        if vp.is_file() {
            py_cmd = format!("\"{}\"", vp.display());
            break;
        }
    }

    let mut deps_text = String::new();
    if let Ok(s) = fs::read_to_string(dir.join("requirements.txt")) {
        deps_text.push_str(&s.to_ascii_lowercase());
    }
    if let Ok(s) = fs::read_to_string(dir.join("pyproject.toml")) {
        deps_text.push_str(&s.to_ascii_lowercase());
    }

    let mut framework = "Python Service";
    let mut options = Vec::new();
    let mut ports = Vec::new();
    let is_asgi = deps_text.contains("fastapi") || deps_text.contains("uvicorn") || deps_text.contains("starlette");

    if dir.join("manage.py").is_file() {
        framework = "Django";
        options.push(format!("{py_cmd} manage.py runserver 127.0.0.1:8000"));
        ports.push(8000);
    } else if dir.join("run.py").is_file() {
        if is_asgi {
            framework = "FastAPI / Starlette";
        }
        options.push(format!("{py_cmd} run.py"));
    } else if is_asgi && dir.join("app").join("main.py").is_file() {
        framework = "FastAPI (Uvicorn)";
        options.push(format!("{py_cmd} -m uvicorn app.main:app --host 127.0.0.1 --port 8000"));
        ports.push(8000);
    } else if is_asgi && dir.join("main.py").is_file() {
        framework = "FastAPI (Uvicorn)";
        options.push(format!("{py_cmd} -m uvicorn main:app --host 127.0.0.1 --port 8000"));
        ports.push(8000);
    } else if dir.join("main.py").is_file() {
        options.push(format!("{py_cmd} main.py"));
    } else if dir.join("app.py").is_file() {
        if deps_text.contains("flask") {
            framework = "Flask";
            ports.push(5000);
        }
        options.push(format!("{py_cmd} app.py"));
    }

    if options.is_empty() {
        return None;
    }

    let install_cmd = if dir.join("requirements.txt").is_file() {
        format!("{py_cmd} -m pip install -r requirements.txt")
    } else {
        String::new()
    };
    let clean = clean_path_str(dir);
    Some(DetectedCandidateVO {
        name: dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("python-service")
            .to_owned(),
        description: String::new(),
        root_dir: clean.clone(),
        work_dir: clean,
        sub_module: String::new(),
        category: "backend".to_owned(),
        language: "Python".to_owned(),
        framework: framework.to_owned(),
        package_manager: "python".to_owned(),
        java_version: String::new(),
        matched_jdk_home: String::new(),
        default_command: options[0].clone(),
        available_scripts: options,
        install_command: install_cmd,
        deps_installed: true,
        inferred_ports: ports,
    })
}

fn detect_dotnet_project(dir: &Path) -> Option<DetectedCandidateVO> {
    let entries = fs::read_dir(dir).ok()?;
    for e in entries.flatten() {
        if !e.path().is_dir()
            && e.file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .ends_with(".csproj")
        {
            let name = e
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("dotnet-service")
                .to_owned();
            let clean = clean_path_str(dir);
            return Some(DetectedCandidateVO {
                name,
                description: String::new(),
                root_dir: clean.clone(),
                work_dir: clean,
                sub_module: String::new(),
                category: "backend".to_owned(),
                language: ".NET / C#".to_owned(),
                framework: "ASP.NET Core".to_owned(),
                package_manager: "dotnet".to_owned(),
                java_version: String::new(),
                matched_jdk_home: String::new(),
                available_scripts: vec!["dotnet run".to_owned()],
                default_command: "dotnet run".to_owned(),
                install_command: String::new(),
                deps_installed: true,
                inferred_ports: Vec::new(),
            });
        }
    }
    None
}
