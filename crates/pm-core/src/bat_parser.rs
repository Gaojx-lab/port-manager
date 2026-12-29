use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use crate::model::ScriptStaticProfileVO;
use crate::win_encoding::detect_and_decode_text;
use crate::win_job::resolve_lnk_target;

fn re_env_ref() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"%([A-Za-z_][A-Za-z0-9_]*)%").unwrap())
}
fn re_port_flag() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)(?:--port|-p|server\.port|listen-addr|http-port)[=\s:]+(\d{2,5})").unwrap()
    })
}
fn re_host_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?:127\.0\.0\.1|0\.0\.0\.0|localhost):(\d{2,5})").unwrap())
}
fn re_local_url() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(
            r#"(?i)https?://(?:127\.0\.0\.1|localhost|0\.0\.0\.0|192\.168\.\d{1,3}\.\d{1,3}|10\.\d{1,3}\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3}):\d{2,5}(?:/[^\s"'<>|`，。；;、\)\]\}]*)?"#,
        )
        .unwrap()
    })
}
fn re_redis_conf() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?m)^\s*port\s+(\d{2,5})\s*$").unwrap())
}
fn re_props_port() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?m)^\s*(?:clientPort|listeners.*:)(\d{2,5})\s*$").unwrap())
}
fn re_timeout_sec() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)\btimeout(?:\.exe)?\s+(?:/t\s+)?(\d+)").unwrap())
}
fn re_exe_token() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"(?i)([a-z0-9_\-\.]+\.(?:exe|bat|cmd|jar))").unwrap())
}

const BUILTIN_SHELL_CMDS: &[&str] = &[
    "echo", "cd", "chdir", "pushd", "popd", "set", "setlocal", "endlocal", "title", "chcp",
    "pause", "timeout", "timeout.exe", "if", "else", "for", "goto", "exit", "cls", "rem", "cmd",
    "cmd.exe",
];

/// 静态解析 `.bat` / `.cmd`（自动穿透 `.lnk` 快捷方式），提取编码、生效工作目录、环境变量、组件与推断端口
pub fn parse_script_profile(entry_path: &str) -> (ScriptStaticProfileVO, bool) {
    let cleaned = PathBuf::from(entry_path.trim());
    let clean_str = cleaned.to_string_lossy().into_owned();
    let default_dir = cleaned
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut profile = ScriptStaticProfileVO {
        raw_entry_path: clean_str.clone(),
        resolved_bat_path: clean_str,
        is_shortcut: false,
        encoding: "UTF-8".to_owned(),
        effective_work_dir: default_dir,
        title: String::new(),
        env_vars: BTreeMap::new(),
        commands: Vec::new(),
        executables: Vec::new(),
        sub_scripts: Vec::new(),
        has_background_start: false,
        has_pause: false,
        delay_seconds: 0,
        service_kind: "general".to_owned(),
        inferred_ports: Vec::new(),
        inferred_urls: Vec::new(),
        script_preview: String::new(),
    };

    if cleaned
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
    {
        profile.is_shortcut = true;
        match resolve_lnk_target(&cleaned) {
            Ok((target, wd)) => {
                profile.resolved_bat_path = target.to_string_lossy().into_owned();
                profile.effective_work_dir = wd.to_string_lossy().into_owned();
            }
            Err(_) => return (profile, false),
        }
    }

    let Ok(raw_bytes) = std::fs::read(&profile.resolved_bat_path) else {
        return (profile, false);
    };

    let (text, enc) = detect_and_decode_text(&raw_bytes);
    profile.encoding = enc;
    profile.script_preview = text.clone();

    let bat_dir = Path::new(&profile.resolved_bat_path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    if profile.effective_work_dir.is_empty() {
        profile.effective_work_dir = bat_dir.clone();
    }

    let mut local_vars: BTreeMap<String, String> = BTreeMap::new();
    local_vars.insert("CD".to_owned(), bat_dir.clone());

    let expand_vars = |s: &str, vars: &BTreeMap<String, String>| -> String {
        let with_dp0 = s
            .replace("%~dp0", &format!("{bat_dir}\\"))
            .replace("%~DP0", &format!("{bat_dir}\\"));
        re_env_ref()
            .replace_all(&with_dp0, |caps: &regex::Captures<'_>| {
                let key = &caps[1];
                for (k, v) in vars {
                    if k.eq_ignore_ascii_case(key) {
                        return v.clone();
                    }
                }
                if let Ok(sys_val) = std::env::var(key)
                    && !sys_val.is_empty()
                {
                    return sys_val;
                }
                caps[0].to_owned()
            })
            .into_owned()
    };

    let mut exe_set = BTreeSet::new();
    let mut sub_set = BTreeSet::new();
    let mut port_set = BTreeSet::new();
    let mut url_list: Vec<String> = Vec::new();
    let mut dir_stack: Vec<String> = Vec::new();

    for raw_line in text.replace("\r\n", "\n").lines() {
        let mut line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        line = line.strip_prefix('@').unwrap_or(line).trim();
        let lower = line.to_ascii_lowercase();

        // 提前对每行（含 rem/echo/set）展开本地变量并捕获前端访问 URL
        let expanded_for_url = expand_vars(line, &local_vars);
        collect_local_urls_into(&expanded_for_url, &mut url_list);

        if lower.starts_with("rem ") || lower == "rem" || lower.starts_with("::") {
            continue;
        }
        if lower.starts_with("echo ") || lower.starts_with("echo.") || lower == "echo off" {
            continue;
        }
        if lower.starts_with("title ") {
            profile.title = line[6..].trim().trim_matches('"').to_owned();
            continue;
        }
        if lower == "pause" || lower.starts_with("pause ") || lower.ends_with("& pause") {
            profile.has_pause = true;
            continue;
        }
        if let Some(caps) = re_timeout_sec().captures(line) {
            if let Ok(sec) = caps[1].parse::<u32>() {
                profile.delay_seconds = profile.delay_seconds.saturating_add(sec);
            }
            continue;
        }
        if lower.starts_with("set ") {
            let assign = line[4..].trim();
            let assign_low = assign.to_ascii_lowercase();
            if assign_low.starts_with("/p ") || assign_low.starts_with("/a ") {
                continue;
            }
            let assign = assign.trim_matches('"');
            if let Some((k, v)) = assign.split_once('=') {
                let k = k.trim();
                let v = expand_vars(v.trim(), &local_vars);
                if !k.is_empty() {
                    local_vars.insert(k.to_owned(), v.clone());
                    if !k.eq_ignore_ascii_case("PATH") && !k.eq_ignore_ascii_case("CLASSPATH") {
                        profile.env_vars.insert(k.to_owned(), v);
                    } else if !v.is_empty() {
                        let summary = if v.chars().count() > 120 {
                            let s: String = v.chars().take(120).collect();
                            format!("{s}...")
                        } else {
                            v
                        };
                        profile.env_vars.insert(k.to_owned(), summary);
                    }
                }
            }
            continue;
        }
        if lower == "popd" || lower.starts_with("popd ") {
            if let Some(prev) = dir_stack.pop() {
                profile.effective_work_dir = prev;
                local_vars.insert("CD".to_owned(), profile.effective_work_dir.clone());
            }
            continue;
        }
        let is_pushd = lower.starts_with("pushd ");
        if lower.starts_with("cd ") || lower.starts_with("chdir ") || is_pushd {
            if let Some(sp) = line.find(' ') {
                let mut arg = strip_shell_suffix(line[sp + 1..].trim());
                if arg.to_ascii_lowercase().starts_with("/d ") {
                    arg = arg[3..].trim();
                }
                let expanded = expand_vars(arg, &local_vars);
                let arg_clean = expanded.trim().trim_matches('"');
                if !arg_clean.is_empty()
                    && !arg_clean.contains('%')
                    && !arg_clean
                        .chars()
                        .any(|c| matches!(c, '<' | '>' | '|' | '*' | '?' | '"'))
                {
                    let p = PathBuf::from(arg_clean);
                    let resolved = if p.is_absolute() {
                        p
                    } else {
                        Path::new(&profile.effective_work_dir).join(p)
                    };
                    if is_pushd {
                        dir_stack.push(profile.effective_work_dir.clone());
                    }
                    profile.effective_work_dir = clean_path_str(&resolved);
                    local_vars.insert("CD".to_owned(), profile.effective_work_dir.clone());
                }
            }
            continue;
        }
        if line.len() == 2
            && line.as_bytes()[1] == b':'
            && line.as_bytes()[0].is_ascii_alphabetic()
        {
            continue;
        }

        let first_word = line
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches('"')
            .to_ascii_lowercase();
        if BUILTIN_SHELL_CMDS.contains(&first_word.as_str()) {
            continue;
        }

        let expanded_cmd = expand_vars(line, &local_vars);
        if lower.starts_with("start ") {
            profile.has_background_start = true;
        }
        if lower.starts_with("call ") && expanded_cmd.len() > 5 {
            let sub = expanded_cmd[5..].trim().trim_matches('"').to_owned();
            if !sub.is_empty() && sub_set.insert(sub.clone()) {
                profile.sub_scripts.push(sub);
            }
        }
        profile.commands.push(expanded_cmd.clone());

        for caps in re_exe_token().captures_iter(&expanded_cmd) {
            let base = Path::new(&caps[1])
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&caps[1])
                .to_owned();
            let low = base.to_ascii_lowercase();
            if low == "cmd.exe" || low == "timeout.exe" {
                continue;
            }
            if (low.ends_with(".bat") || low.ends_with(".cmd")) && sub_set.insert(base.clone()) {
                profile.sub_scripts.push(base.clone());
            }
            if exe_set.insert(base.clone()) {
                profile.executables.push(base);
            }
        }
        for caps in re_port_flag().captures_iter(&expanded_cmd) {
            if let Ok(p) = caps[1].parse::<u16>()
                && p > 0
            {
                port_set.insert(p);
            }
        }
        for caps in re_host_port().captures_iter(&expanded_cmd) {
            if let Ok(p) = caps[1].parse::<u16>()
                && p > 0
            {
                port_set.insert(p);
            }
        }
    }

    infer_middleware_ports_and_kind(&mut profile, &mut port_set);
    profile.inferred_ports = port_set.into_iter().collect();
    sort_frontend_urls_first(&mut url_list);
    profile.inferred_urls = url_list;
    if !profile.inferred_ports.is_empty() && profile.service_kind == "general" {
        profile.service_kind = "server".to_owned();
    }

    (profile, true)
}

/// 从任意文本（脚本或日志）中提取本地/局域网 HTTP(S) 访问地址（归一化 0.0.0.0 -> 127.0.0.1 并去重）
pub fn extract_local_urls_from_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    collect_local_urls_into(text, &mut out);
    sort_frontend_urls_first(&mut out);
    out
}

pub fn normalize_access_url(raw: &str) -> Option<String> {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | ']' | '}' | '.' | '。' | '，'));
    if trimmed.is_empty() || trimmed.contains('%') {
        return None;
    }
    let with_scheme = if trimmed.to_ascii_lowercase().starts_with("http://")
        || trimmed.to_ascii_lowercase().starts_with("https://")
    {
        trimmed.to_owned()
    } else if trimmed.starts_with("127.0.0.1:")
        || trimmed.to_ascii_lowercase().starts_with("localhost:")
        || trimmed.starts_with("0.0.0.0:")
    {
        format!("http://{trimmed}")
    } else {
        return None;
    };
    Some(with_scheme.replace("://0.0.0.0:", "://127.0.0.1:"))
}

pub fn canonical_url_key(url: &str) -> String {
    url.trim()
        .to_ascii_lowercase()
        .replace("://localhost:", "://127.0.0.1:")
        .replace("://0.0.0.0:", "://127.0.0.1:")
        .trim_end_matches('/')
        .to_owned()
}

fn collect_local_urls_into(text: &str, out: &mut Vec<String>) {
    for m in re_local_url().find_iter(text) {
        if let Some(norm) = normalize_access_url(m.as_str()) {
            let key = canonical_url_key(&norm);
            if !out.iter().any(|ex| canonical_url_key(ex) == key) {
                out.push(norm);
            }
        }
    }
}

fn url_frontend_priority(url: &str) -> u8 {
    let low = url.to_ascii_lowercase();
    let after_scheme = low
        .strip_prefix("http://")
        .or_else(|| low.strip_prefix("https://"))
        .unwrap_or(&low);
    let path = after_scheme
        .find('/')
        .map(|i| &after_scheme[i..])
        .unwrap_or("");
    if path.is_empty() || path == "/" {
        0
    } else if path.contains("/docs")
        || path.contains("/openapi")
        || path.contains("/swagger")
        || path.contains("/api")
        || path.contains("/health")
    {
        2
    } else {
        1
    }
}

pub fn sort_frontend_urls_first(urls: &mut [String]) {
    urls.sort_by_key(|u| url_frontend_priority(u));
}

fn infer_middleware_ports_and_kind(
    profile: &mut ScriptStaticProfileVO,
    ports: &mut BTreeSet<u16>,
) {
    let base = Path::new(&profile.raw_entry_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let joined = format!(
        "{} {} {}",
        profile.commands.join(" "),
        profile.effective_work_dir,
        base
    )
    .to_ascii_lowercase();

    if joined.contains("frpc") {
        profile.service_kind = "client".to_owned();
        return;
    }

    let wd = Path::new(&profile.effective_work_dir);
    if joined.contains("redis-server") || joined.contains("redis") {
        profile.service_kind = "server".to_owned();
        let conf_port = read_port_from_file_regex(&wd.join("redis.conf"), re_redis_conf())
            .or_else(|| {
                read_port_from_file_regex(&wd.join("redis.windows.conf"), re_redis_conf())
            });
        ports.insert(conf_port.unwrap_or(6379));
    }
    if joined.contains("consul") {
        profile.service_kind = "server".to_owned();
        ports.insert(8500);
    }
    if joined.contains("nacos") {
        profile.service_kind = "server".to_owned();
        ports.insert(8848);
        ports.insert(9848);
    }
    if joined.contains("elasticsearch") {
        profile.service_kind = "server".to_owned();
        ports.insert(9200);
        ports.insert(9300);
    }
    if joined.contains("zookeeper") {
        profile.service_kind = "server".to_owned();
        let p = read_port_from_file_regex(
            &wd.join("../../config/zookeeper.properties"),
            re_props_port(),
        );
        ports.insert(p.unwrap_or(2181));
    }
    if joined.contains("kafka") {
        profile.service_kind = "server".to_owned();
        let p = read_port_from_file_regex(
            &wd.join("../../config/server.properties"),
            re_props_port(),
        );
        ports.insert(p.unwrap_or(9092));
    }
}

fn read_port_from_file_regex(path: &Path, re: &Regex) -> Option<u16> {
    let raw = std::fs::read(path).ok()?;
    let (txt, _) = detect_and_decode_text(&raw);
    let caps = re.captures(&txt)?;
    let p = caps[1].parse::<u16>().ok()?;
    (p > 0).then_some(p)
}

fn strip_shell_suffix(s: &str) -> &str {
    let mut in_quotes = false;
    for (idx, ch) in s.char_indices() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && matches!(ch, '&' | '|' | '>' | '<') {
            return s[..idx].trim();
        }
    }
    s.trim()
}

pub fn clean_path_str(p: &Path) -> String {
    let mut comps = Vec::new();
    for c in p.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !comps.is_empty() {
                    comps.pop();
                }
            }
            other => comps.push(other),
        }
    }
    let out: PathBuf = comps.into_iter().collect();
    out.to_string_lossy().into_owned()
}
