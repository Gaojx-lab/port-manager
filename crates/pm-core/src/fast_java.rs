use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Instant, UNIX_EPOCH};

use chrono::Local;
use regex::Regex;
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::bat_parser::clean_path_str;
use crate::model::{ProjectConfigItem, ToolchainSummaryVO};
use crate::project_detector::{PomInfo, parse_pom_file};
use crate::toolchain::{build_process_env, normalize_java_major};
use crate::win_job::{CREATE_NO_WINDOW, ManagedJob};

fn re_java_pkg() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?m)^\s*package\s+([a-zA-Z0-9_\.]+)\s*;").unwrap())
}
fn re_boot_ann() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"@(?:SpringBootApplication|SpringCloudApplication|EnableAutoConfiguration)\b")
            .unwrap()
    })
}
fn re_java_main() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\bpublic\s+static\s+void\s+main\s*\(").unwrap())
}
fn re_maven_at_token() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"@[a-zA-Z0-9_\.\-]+@").unwrap())
}
fn re_pom_placeholder() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\$\{([^}]+)\}").unwrap())
}
fn re_release_java() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"JAVA_VERSION="([^"]+)""#).unwrap())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirFingerprint {
    pub file_count: usize,
    pub total_bytes: u64,
    pub max_mod_nano: u128,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MavenBuildStamp {
    pub main_class: String,
    pub jdk_home: String,
    pub pom_fp: DirFingerprint,
    pub java_fp: DirFingerprint,
    pub res_fp: DirFingerprint,
    pub built_at: String,
}

/// 拆分 JVM 参数行（支持双引号/单引号）
pub fn split_jvm_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote: Option<char> = None;
    for ch in raw.trim().chars() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
            continue;
        }
        if ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 扫描模块 `src/main/java` 提取 Spring Boot 启动主类全限定名
pub fn find_spring_boot_main_class(mod_dir: &Path) -> Option<String> {
    let java_root = mod_dir.join("src").join("main").join("java");
    if !java_root.is_dir() {
        return None;
    }
    let mut best_main = String::new();
    let mut fallback_main = String::new();
    let mut stack = vec![java_root];

    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) != Some("java") {
                continue;
            }
            let Ok(txt) = fs::read_to_string(&p) else {
                continue;
            };
            let has_main = re_java_main().is_match(&txt);
            let has_boot = re_boot_ann().is_match(&txt);
            if !has_main && !has_boot {
                continue;
            }
            let cls = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_owned();
            let full = if let Some(caps) = re_java_pkg().captures(&txt) {
                format!("{}.{cls}", &caps[1])
            } else {
                cls
            };
            if has_boot && has_main {
                return Some(full);
            }
            if has_boot && best_main.is_empty() {
                best_main = full;
            } else if has_main && fallback_main.is_empty() {
                fallback_main = full;
            }
        }
    }

    if !best_main.is_empty() {
        Some(best_main)
    } else if !fallback_main.is_empty() {
        Some(fallback_main)
    } else {
        None
    }
}

/// 基于 Maven `<modules>` 与 `<dependencies>` 有向图 BFS，毫秒级计算目标模块及其真实本地上游依赖的 POM/Java/资源指纹
pub fn compute_maven_fingerprints(
    root_dir: &Path,
    mod_dir: &Path,
    is_multi: bool,
) -> (DirFingerprint, DirFingerprint, DirFingerprint) {
    let mut pom_fp = DirFingerprint::default();
    let mut java_fp = DirFingerprint::default();
    let mut res_fp = DirFingerprint::default();

    let relevant = resolve_relevant_maven_module_dirs(root_dir, mod_dir, is_multi, Some(&mut pom_fp));
    for d in relevant {
        scan_dir_ext_fp(&d.join("src").join("main").join("java"), Some(".java"), &mut java_fp);
    }
    scan_dir_ext_fp(&mod_dir.join("src").join("main").join("resources"), None, &mut res_fp);
    (pom_fp, java_fp, res_fp)
}

fn resolve_relevant_maven_module_dirs(
    root_dir: &Path,
    mod_dir: &Path,
    is_multi: bool,
    mut pom_fp: Option<&mut DirFingerprint>,
) -> Vec<PathBuf> {
    let clean_mod = PathBuf::from(clean_path_str(mod_dir));
    if !is_multi || !root_dir.is_dir() {
        if let Some(fp) = pom_fp
            && let Ok(meta) = fs::metadata(clean_mod.join("pom.xml"))
        {
            update_fp(fp, &meta);
        }
        return vec![clean_mod];
    }

    let mut mod_map: HashMap<String, (PathBuf, Vec<String>)> = HashMap::new();
    let mut cur_artifact = String::new();
    let mut visited_dirs = HashSet::new();

    fn walk_poms(
        dir: &Path,
        depth: usize,
        clean_mod_low: &str,
        visited: &mut HashSet<String>,
        pom_fp: &mut Option<&mut DirFingerprint>,
        mod_map: &mut HashMap<String, (PathBuf, Vec<String>)>,
        cur_artifact: &mut String,
    ) {
        if depth > 6 {
            return;
        }
        let clean_d = clean_path_str(dir);
        let key = clean_d.to_ascii_lowercase();
        if !visited.insert(key.clone()) {
            return;
        }
        let pom_path = Path::new(&clean_d).join("pom.xml");
        let Ok(meta) = fs::metadata(&pom_path) else {
            return;
        };
        if meta.is_dir() {
            return;
        }
        if let Some(fp) = pom_fp.as_mut() {
            update_fp(fp, &meta);
        }
        if let Some((pom, _)) = parse_pom_file(&pom_path) {
            if !pom.artifact_id.is_empty() {
                let deps: Vec<String> = pom
                    .dependencies
                    .iter()
                    .filter(|d| !d.artifact_id.is_empty())
                    .map(|d| d.artifact_id.clone())
                    .collect();
                if key == clean_mod_low {
                    *cur_artifact = pom.artifact_id.clone();
                }
                mod_map.insert(pom.artifact_id.clone(), (PathBuf::from(&clean_d), deps));
            }
            for sm in &pom.modules {
                let trimmed = sm.trim();
                if !trimmed.is_empty() {
                    walk_poms(
                        &Path::new(&clean_d).join(trimmed),
                        depth + 1,
                        clean_mod_low,
                        visited,
                        pom_fp,
                        mod_map,
                        cur_artifact,
                    );
                }
            }
        }
    }

    let clean_mod_low = clean_mod.to_string_lossy().to_ascii_lowercase();
    walk_poms(
        root_dir,
        0,
        &clean_mod_low,
        &mut visited_dirs,
        &mut pom_fp,
        &mut mod_map,
        &mut cur_artifact,
    );
    walk_poms(
        &clean_mod,
        0,
        &clean_mod_low,
        &mut visited_dirs,
        &mut pom_fp,
        &mut mod_map,
        &mut cur_artifact,
    );

    let mut relevant = vec![clean_mod];
    if !cur_artifact.is_empty() {
        let mut seen = HashSet::new();
        seen.insert(cur_artifact.clone());
        let mut queue = VecDeque::new();
        queue.push_back(cur_artifact);
        while let Some(cur) = queue.pop_front() {
            if let Some((_, deps)) = mod_map.get(&cur) {
                for dep in deps {
                    if !seen.contains(dep)
                        && let Some((dep_dir, _)) = mod_map.get(dep)
                    {
                        seen.insert(dep.clone());
                        relevant.push(dep_dir.clone());
                        queue.push_back(dep.clone());
                    }
                }
            }
        }
    }
    relevant
}

/// 收集 `<scope>system</scope>` 本地私有 Jar 绝对路径（展开 `${...}` 属性占位符）
pub fn collect_maven_system_scope_jars(
    root_dir: &Path,
    mod_dir: &Path,
    is_multi: bool,
) -> Vec<PathBuf> {
    let relevant = resolve_relevant_maven_module_dirs(root_dir, mod_dir, is_multi, None);
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for d in relevant {
        let Some((pom, _)) = parse_pom_file(&d.join("pom.xml")) else {
            continue;
        };
        let has_sys = pom
            .dependencies
            .iter()
            .any(|dep| dep.scope.eq_ignore_ascii_case("system") && !dep.system_path.is_empty());
        if !has_sys {
            continue;
        }
        let props = build_effective_pom_props(root_dir, &d, &pom);
        for dep in &pom.dependencies {
            if !dep.scope.eq_ignore_ascii_case("system") || dep.system_path.is_empty() {
                continue;
            }
            let expanded = expand_pom_placeholders(&dep.system_path, &props);
            let native = PathBuf::from(expanded.replace('/', r"\"));
            let resolved = if native.is_absolute() {
                native
            } else {
                d.join(native)
            };
            let clean = PathBuf::from(clean_path_str(&resolved));
            if clean.is_file() && seen.insert(clean.to_string_lossy().to_ascii_lowercase()) {
                out.push(clean);
            }
        }
    }
    out
}

fn build_effective_pom_props(
    root_dir: &Path,
    decl_mod_dir: &Path,
    mod_pom: &PomInfo,
) -> BTreeMap<String, String> {
    let mut props = BTreeMap::new();
    let merge_from = |pom_file: &Path, props: &mut BTreeMap<String, String>| {
        if let Some((pm, _)) = parse_pom_file(pom_file) {
            for (k, v) in pm.properties {
                props.insert(k, v);
            }
        }
    };

    if root_dir.is_dir() {
        merge_from(&root_dir.join("pom.xml"), &mut props);
        if let Ok(rel) = decl_mod_dir.strip_prefix(root_dir) {
            let mut cur = root_dir.to_path_buf();
            let comps: Vec<_> = rel.components().collect();
            for comp in comps.iter().take(comps.len().saturating_sub(1)) {
                cur.push(comp);
                merge_from(&cur.join("pom.xml"), &mut props);
            }
        }
    }
    if !mod_pom.parent_artifact_id.is_empty() {
        let rel = if mod_pom.parent_relative_path.is_empty() {
            "../pom.xml"
        } else {
            &mod_pom.parent_relative_path
        };
        let mut cand = decl_mod_dir.join(rel);
        if cand.is_dir() {
            cand = cand.join("pom.xml");
        }
        merge_from(&cand, &mut props);
    }
    for (k, v) in &mod_pom.properties {
        props.insert(k.clone(), v.clone());
    }

    let mod_slash = clean_path_str(decl_mod_dir).replace('\\', "/");
    props.insert("project.basedir".to_owned(), mod_slash.clone());
    props.insert("basedir".to_owned(), mod_slash.clone());
    props.insert("pom.basedir".to_owned(), mod_slash.clone());
    let root_slash = if root_dir.is_dir() {
        clean_path_str(root_dir).replace('\\', "/")
    } else {
        mod_slash
    };
    props.insert("maven.multiModuleProjectDirectory".to_owned(), root_slash);

    let ver = if !mod_pom.version.is_empty() {
        &mod_pom.version
    } else {
        &mod_pom.parent_version
    };
    if !ver.is_empty() {
        props.insert("project.version".to_owned(), ver.to_owned());
        props.insert("version".to_owned(), ver.to_owned());
    }
    let grp = if !mod_pom.group_id.is_empty() {
        &mod_pom.group_id
    } else {
        &mod_pom.parent_group_id
    };
    if !grp.is_empty() {
        props.insert("project.groupId".to_owned(), grp.to_owned());
    }
    if !mod_pom.artifact_id.is_empty() {
        props.insert("project.artifactId".to_owned(), mod_pom.artifact_id.clone());
    }
    props
}

fn expand_pom_placeholders(input: &str, props: &BTreeMap<String, String>) -> String {
    let mut cur = input.to_owned();
    for _ in 0..5 {
        if !cur.contains("${") {
            break;
        }
        let next = re_pom_placeholder()
            .replace_all(&cur, |caps: &regex::Captures<'_>| {
                props
                    .get(caps[1].trim())
                    .cloned()
                    .unwrap_or_else(|| caps[0].to_owned())
            })
            .into_owned();
        if next == cur {
            break;
        }
        cur = next;
    }
    cur
}

fn scan_dir_ext_fp(dir: &Path, ext_low: Option<&str>, fp: &mut DirFingerprint) {
    if !dir.is_dir() {
        return;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if let Some(ext) = ext_low
                && !e.file_name().to_string_lossy().to_ascii_lowercase().ends_with(ext)
            {
                continue;
            }
            if let Ok(meta) = e.metadata() {
                update_fp(fp, &meta);
            }
        }
    }
}

fn update_fp(fp: &mut DirFingerprint, meta: &fs::Metadata) {
    fp.file_count += 1;
    fp.total_bytes = fp.total_bytes.saturating_add(meta.len());
    let ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    if ns > fp.max_mod_nano {
        fp.max_mod_nano = ns;
    }
}

fn has_compiled_classes(mod_dir: &Path) -> bool {
    fs::read_dir(mod_dir.join("target").join("classes"))
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

fn sync_modified_resources(mod_dir: &Path) -> bool {
    let src_res = mod_dir.join("src").join("main").join("resources");
    let dst_res = mod_dir.join("target").join("classes");
    if !src_res.is_dir() {
        return true;
    }
    let mut stack = vec![src_res.clone()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let Ok(rel) = p.strip_prefix(&src_res) else {
                continue;
            };
            let target = dst_res.join(rel);
            if let (Ok(sm), Ok(dm)) = (e.metadata(), fs::metadata(&target))
                && dm.len() == sm.len()
                && sm.modified().ok() <= dm.modified().ok()
            {
                continue;
            }
            let Ok(raw) = fs::read(&p) else {
                return false;
            };
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(ext.as_str(), "yml" | "yaml" | "properties" | "xml")
                && let Ok(txt) = std::str::from_utf8(&raw)
                && re_maven_at_token().is_match(txt)
            {
                return false;
            }
            if let Some(par) = target.parent()
                && fs::create_dir_all(par).is_err()
            {
                return false;
            }
            if fs::write(&target, &raw).is_err() {
                return false;
            }
        }
    }
    true
}

fn collect_local_sibling_module_classes(
    root_dir: &Path,
    cur_mod_dir: &Path,
) -> HashMap<String, PathBuf> {
    let mut res = HashMap::new();
    if !root_dir.is_dir() {
        return res;
    }
    let cur_low = clean_path_str(cur_mod_dir).to_ascii_lowercase();
    let mut visited = HashSet::new();
    let mut stack = vec![(root_dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        if depth > 6 {
            continue;
        }
        let clean = clean_path_str(&d);
        let key = clean.to_ascii_lowercase();
        if !visited.insert(key.clone()) {
            continue;
        }
        let Some((pom, _)) = parse_pom_file(&d.join("pom.xml")) else {
            continue;
        };
        if key != cur_low
            && !pom.artifact_id.is_empty()
            && !pom.packaging.eq_ignore_ascii_case("pom")
        {
            let cls = d.join("target").join("classes");
            if cls.is_dir() {
                res.insert(pom.artifact_id.clone(), cls);
            }
        }
        for sm in &pom.modules {
            let trimmed = sm.trim();
            if !trimmed.is_empty() {
                stack.push((d.join(trimmed), depth + 1));
            }
        }
    }
    res
}

/// 组装本地优先运行时 Classpath（自身 target/classes -> 同仓上游 target/classes -> 依赖 Jar -> system scope Jar）
pub fn assemble_runtime_classpath(
    mod_dir: &Path,
    root_dir: &Path,
    cp_txt_path: &Path,
    is_multi: bool,
) -> std::io::Result<Vec<String>> {
    let cp_raw = fs::read_to_string(cp_txt_path)?;
    let mut entries = Vec::with_capacity(128);
    let mut seen = HashSet::new();
    let mut add = |p: String| {
        let clean = clean_path_str(Path::new(p.trim()));
        if !clean.is_empty() && clean != "." && seen.insert(clean.to_ascii_lowercase()) {
            entries.push(clean);
        }
    };

    add(mod_dir.join("target").join("classes").to_string_lossy().into_owned());
    let siblings = if is_multi {
        collect_local_sibling_module_classes(root_dir, mod_dir)
    } else {
        HashMap::new()
    };

    for part in cp_raw.trim().split(';') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let base_jar = Path::new(p)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("");
        for (art_id, local_cls) in &siblings {
            if base_jar.starts_with(&format!("{art_id}-"))
                && base_jar.to_ascii_lowercase().ends_with(".jar")
            {
                add(local_cls.to_string_lossy().into_owned());
                break;
            }
        }
        add(p.to_owned());
    }

    for sys_jar in collect_maven_system_scope_jars(root_dir, mod_dir, is_multi) {
        add(sys_jar.to_string_lossy().into_owned());
    }
    Ok(entries)
}

/// 生成 JDK 9+ `@argfile` 参数文件，突破 Windows 命令行长度限制
pub fn write_java_arg_file(arg_file_path: &Path, cp_entries: &[String]) -> std::io::Result<()> {
    if let Some(par) = arg_file_path.parent() {
        fs::create_dir_all(par)?;
    }
    let joined: Vec<String> = cp_entries
        .iter()
        .map(|e| clean_path_str(Path::new(e)).replace('\\', "/"))
        .collect();
    let content = format!("-cp \"{}\"\r\n", joined.join(";"));
    fs::write(arg_file_path, content)
}

/// 生成 JDK 8 兼容的 IDEA 同款 Manifest Class-Path Pathing Jar（严格按 72 字节换行）
pub fn write_pathing_jar(jar_path: &Path, cp_entries: &[String]) -> std::io::Result<()> {
    if let Some(par) = jar_path.parent() {
        fs::create_dir_all(par)?;
    }
    let mut uris = Vec::with_capacity(cp_entries.len());
    for e in cp_entries {
        let clean = clean_path_str(Path::new(e));
        let mut slash = clean.replace('\\', "/").replace(' ', "%20");
        if Path::new(&clean).is_dir() && !slash.ends_with('/') {
            slash.push('/');
        }
        if slash.starts_with('/') {
            uris.push(format!("file:{slash}"));
        } else {
            uris.push(format!("file:/{slash}"));
        }
    }

    let mut mf = String::from("Manifest-Version: 1.0\r\n");
    write_wrapped_manifest_header(&mut mf, &format!("Class-Path: {}", uris.join(" ")));
    mf.push_str("\r\n");

    let file = File::create(jar_path)?;
    let mut zw = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zw.start_file("META-INF/MANIFEST.MF", opts)
        .map_err(std::io::Error::other)?;
    zw.write_all(mf.as_bytes())?;
    zw.finish().map_err(std::io::Error::other)?;
    Ok(())
}

fn write_wrapped_manifest_header(out: &mut String, line: &str) {
    let bytes = line.as_bytes();
    if bytes.len() <= 70 {
        out.push_str(line);
        out.push_str("\r\n");
        return;
    }
    // URI 仅含 ASCII 字节，安全按字节切片
    out.push_str(&line[..70]);
    out.push_str("\r\n");
    let mut pos = 70;
    while pos < bytes.len() {
        let end = (pos + 69).min(bytes.len());
        out.push(' ');
        out.push_str(&line[pos..end]);
        out.push_str("\r\n");
        pos = end;
    }
}

fn detect_jdk_major(jdk_home: &str, declared_ver: &str) -> u32 {
    if let Ok(n) = normalize_java_major(declared_ver).parse::<u32>()
        && n > 0
    {
        return n;
    }
    if let Ok(raw) = fs::read_to_string(Path::new(jdk_home).join("release"))
        && let Some(caps) = re_release_java().captures(&raw)
        && let Ok(n) = normalize_java_major(&caps[1]).parse::<u32>()
        && n > 0
    {
        return n;
    }
    if Path::new(jdk_home)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().contains("1.8"))
    {
        return 8;
    }
    17
}

fn append_line(log_path: &Path, text: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = write!(f, "[{}] {text}\r\n", Local::now().format("%H:%M:%S"));
    }
}

fn run_sub_step(
    job: &Arc<ManagedJob>,
    is_stopping: &dyn Fn() -> bool,
    work_dir: &Path,
    env: &[(String, String)],
    log_path: &Path,
    shell_cmd: &str,
) -> Result<i32, i32> {
    if is_stopping() {
        return Err(-1);
    }
    let lf = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path)
        .map_err(|_| -1)?;
    let lf_err = lf.try_clone().map_err(|_| -1)?;

    let mut cmd = Command::new("cmd.exe");
    cmd.raw_arg(format!("/d /s /c \"chcp 65001 >nul && {shell_cmd}\""));
    cmd.current_dir(work_dir);
    cmd.env_clear();
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    cmd.stdout(Stdio::from(lf));
    cmd.stderr(Stdio::from(lf_err));
    cmd.stdin(Stdio::null());
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().map_err(|_| -1)?;
    if job.assign_process(child.id()).is_err() {
        let _ = child.kill();
        return Err(-1);
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    if code == 0 { Ok(0) } else { Err(code) }
}

/// 执行 Maven Spring Boot 四级增量检测 + 直接拉起 `java.exe` 秒开流水线
#[allow(clippy::too_many_arguments)]
pub fn execute_smart_maven_pipeline(
    cfg: &ProjectConfigItem,
    main_class: &str,
    effective_jdk: &str,
    tc: &ToolchainSummaryVO,
    cache_dir: &Path,
    job: &Arc<ManagedJob>,
    log_path: &Path,
    force_rebuild: bool,
    is_stopping: impl Fn() -> bool,
) -> i32 {
    let is_multi = !cfg.sub_module.is_empty();
    let root_dir = PathBuf::from(&cfg.root_dir);
    let mod_dir = if is_multi {
        Path::new(&cfg.work_dir).join(&cfg.sub_module)
    } else {
        PathBuf::from(&cfg.work_dir)
    };

    let _ = fs::create_dir_all(cache_dir);
    let stamp_path = cache_dir.join(format!("{}.stamp.json", cfg.id));
    let cp_txt_path = cache_dir.join(format!("{}.cp.txt", cfg.id));

    if force_rebuild {
        clear_java_build_cache(cache_dir, &cfg.id);
    }
    let env = build_process_env(effective_jdk, &cfg.env_overrides, tc);

    let scan_t0 = Instant::now();
    let (pom_fp, java_fp, res_fp) = compute_maven_fingerprints(&root_dir, &mod_dir, is_multi);
    let scan_ms = (scan_t0.elapsed().as_micros() as f64) / 1000.0;

    let old_stamp = fs::read(&stamp_path)
        .ok()
        .and_then(|b| serde_json::from_slice::<MavenBuildStamp>(&b).ok())
        .filter(|s| s.main_class == main_class && s.jdk_home == effective_jdk);
    let cp_exists = cp_txt_path.is_file();
    let classes_ready = has_compiled_classes(&mod_dir);

    let save_stamp = || {
        let (p2, j2, r2) = compute_maven_fingerprints(&root_dir, &mod_dir, is_multi);
        let st = MavenBuildStamp {
            main_class: main_class.to_owned(),
            jdk_home: effective_jdk.to_owned(),
            pom_fp: p2,
            java_fp: j2,
            res_fp: r2,
            built_at: Local::now().to_rfc3339(),
        };
        if let Ok(raw) = serde_json::to_vec_pretty(&st) {
            let _ = fs::write(&stamp_path, raw);
        }
    };

    match old_stamp {
        Some(ref st)
            if !force_rebuild
                && cp_exists
                && classes_ready
                && st.pom_fp == pom_fp
                && st.java_fp == java_fp
                && st.res_fp == res_fp =>
        {
            append_line(
                log_path,
                &format!(
                    ">>> [智能增量引擎] 源码与配置零变更 (指纹扫描 {scan_ms:.1}ms)，跳过 Maven 直接极速拉起 JVM！"
                ),
            );
        }
        Some(ref st)
            if !force_rebuild
                && cp_exists
                && classes_ready
                && st.pom_fp == pom_fp
                && st.java_fp == java_fp
                && st.res_fp != res_fp =>
        {
            if sync_modified_resources(&mod_dir) {
                append_line(
                    log_path,
                    &format!(
                        ">>> [智能增量引擎] 仅配置文件更新 (扫描 {scan_ms:.1}ms)，已完成热同步并跳过 Maven 编译！"
                    ),
                );
                save_stamp();
            } else {
                append_line(
                    log_path,
                    ">>> [智能增量引擎] 检测到含 Maven 占位符的资源更新，正在执行 process-resources...",
                );
                let cmd = if is_multi {
                    format!("mvn -pl {} process-resources", cfg.sub_module)
                } else {
                    "mvn process-resources".to_owned()
                };
                if let Err(c) = run_sub_step(job, &is_stopping, Path::new(&cfg.work_dir), &env, log_path, &cmd) {
                    return c;
                }
                save_stamp();
            }
        }
        Some(ref st) if !force_rebuild && cp_exists && st.pom_fp == pom_fp => {
            append_line(
                log_path,
                ">>> [智能增量引擎] 检测到 Java 源码修改，正在执行快速增量 compile...",
            );
            let cmd = if is_multi {
                format!("mvn -pl {} -am compile -Dmaven.test.skip=true", cfg.sub_module)
            } else {
                "mvn compile -Dmaven.test.skip=true".to_owned()
            };
            if let Err(c) = run_sub_step(job, &is_stopping, Path::new(&cfg.work_dir), &env, log_path, &cmd) {
                return c;
            }
            save_stamp();
        }
        _ => {
            if force_rebuild {
                append_line(
                    log_path,
                    ">>> [智能增量引擎] 正在执行强制全量编译并刷新 Classpath 缓存...",
                );
            } else {
                append_line(
                    log_path,
                    ">>> [智能增量引擎] 首次构建或 pom.xml 变更，正在编译并生成 Classpath 缓存（后续零改动启动秒开）...",
                );
            }
            let cp_str = cp_txt_path.to_string_lossy();
            let full_cmd = if is_multi {
                format!(
                    "mvn -pl {} -am install -Dmaven.test.skip=true -Dspring-boot.repackage.skip=true && mvn -pl {} dependency:build-classpath -DincludeScope=runtime \"-Dmdep.outputFile={cp_str}\"",
                    cfg.sub_module, cfg.sub_module
                )
            } else {
                format!(
                    "mvn compile dependency:build-classpath -DincludeScope=runtime \"-Dmdep.outputFile={cp_str}\" -Dmaven.test.skip=true"
                )
            };
            if let Err(c) = run_sub_step(job, &is_stopping, Path::new(&cfg.work_dir), &env, log_path, &full_cmd) {
                return c;
            }
            save_stamp();
        }
    }

    if is_stopping() {
        return 0;
    }

    let cp_entries = match assemble_runtime_classpath(&mod_dir, &root_dir, &cp_txt_path, is_multi) {
        Ok(list) if !list.is_empty() => list,
        _ => {
            append_line(
                log_path,
                ">>> [提示] Classpath 缓存读取异常，自动回退标准 Maven 启动命令...",
            );
            return run_sub_step(
                job,
                &is_stopping,
                Path::new(&cfg.work_dir),
                &env,
                log_path,
                &cfg.start_command,
            )
            .unwrap_or_else(|c| c);
        }
    };

    let java_exe = Path::new(effective_jdk).join("bin").join("java.exe");
    let jdk_major = detect_jdk_major(effective_jdk, &cfg.java_version);
    let mut args = vec![
        "-Dfile.encoding=UTF-8".to_owned(),
        "-Dspring.output.ansi.enabled=NEVER".to_owned(),
    ];
    args.extend(split_jvm_args(&cfg.jvm_args));

    if jdk_major >= 9 {
        let arg_file = cache_dir.join(format!("{}.argfile", cfg.id));
        if let Err(e) = write_java_arg_file(&arg_file, &cp_entries) {
            append_line(log_path, &format!(">>> [错误] 写入 @argfile 失败: {e}"));
            return 1;
        }
        args.push(format!("@{}", arg_file.display()));
        args.push(main_class.to_owned());
    } else {
        let pathing_jar = cache_dir.join(format!("{}_pathing.jar", cfg.id));
        if let Err(e) = write_pathing_jar(&pathing_jar, &cp_entries) {
            append_line(log_path, &format!(">>> [错误] 写入 JDK 8 Pathing Jar 失败: {e}"));
            return 1;
        }
        args.push("-cp".to_owned());
        args.push(pathing_jar.to_string_lossy().into_owned());
        args.push(main_class.to_owned());
    }

    if !cfg.spring_profile.trim().is_empty() {
        args.push(format!(
            "--spring.profiles.active={}",
            cfg.spring_profile.trim()
        ));
    }

    append_line(
        log_path,
        &format!(
            ">>> 正在直接启动主类: {main_class} (JDK {jdk_major}, 依赖项 {} 个)",
            cp_entries.len()
        ),
    );

    let Ok(lf) = OpenOptions::new().create(true).append(true).open(log_path) else {
        return 1;
    };
    let Ok(lf_err) = lf.try_clone() else {
        return 1;
    };

    let mut java_cmd = Command::new(&java_exe);
    java_cmd.args(&args);
    java_cmd.current_dir(&mod_dir);
    java_cmd.env_clear();
    java_cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    java_cmd.stdout(Stdio::from(lf));
    java_cmd.stderr(Stdio::from(lf_err));
    java_cmd.stdin(Stdio::null());
    java_cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(mut child) = java_cmd.spawn() else {
        append_line(log_path, ">>> [错误] 拉起 java.exe 失败");
        return 1;
    };
    if job.assign_process(child.id()).is_err() {
        let _ = child.kill();
        return 1;
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

pub fn clear_java_build_cache(cache_dir: &Path, project_id: &str) {
    let _ = fs::remove_file(cache_dir.join(format!("{project_id}.stamp.json")));
    let _ = fs::remove_file(cache_dir.join(format!("{project_id}.cp.txt")));
    let _ = fs::remove_file(cache_dir.join(format!("{project_id}.argfile")));
    let _ = fs::remove_file(cache_dir.join(format!("{project_id}_pathing.jar")));
}
