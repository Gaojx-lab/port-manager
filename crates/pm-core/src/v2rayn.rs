use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

use crate::bat_parser::clean_path_str;
use crate::config::{AppError, AppResult};
use crate::model::{V2RayNNodeVO, V2RayNSubVO};
use crate::store_util::generate_id;
use crate::win_job::{ManagedJob, configure_silent_command};
use crate::win_process::{inspect_process_opt, process_exists, snapshot_processes};

/// 后端内部完整节点结构（包含敏感认证字段，严禁序列化下发给展示层）
#[derive(Debug, Clone, Default)]
pub struct V2RayNProfileFull {
    pub index_id: String,
    pub config_type: i32,
    pub core_type: i32,
    pub sub_id: String,
    pub sub_name: String,
    pub remarks: String,
    pub address: String,
    pub port: u16,
    pub password: String,
    pub username: String,
    pub id: String,
    pub alter_id: i32,
    pub security: String,
    pub network: String,
    pub header_type: String,
    pub request_host: String,
    pub path: String,
    pub stream_security: String,
    pub allow_insecure: String,
    pub sni: String,
    pub alpn: String,
    pub fingerprint: String,
    pub public_key: String,
    pub short_id: String,
    pub spider_x: String,
    pub flow: String,
    pub proto_extra: String,
    pub transport_extra: String,
    pub cached_delay_ms: i32,
    pub sort_order: i32,
}

pub fn protocol_name_by_config_type(ct: i32) -> String {
    match ct {
        1 => "VMess".to_owned(),
        2 => "Custom".to_owned(),
        3 => "Shadowsocks".to_owned(),
        4 => "SOCKS".to_owned(),
        5 => "VLESS".to_owned(),
        6 => "Trojan".to_owned(),
        7 => "Hysteria2".to_owned(),
        8 => "TUIC".to_owned(),
        9 => "WireGuard".to_owned(),
        10 => "HTTP".to_owned(),
        11 => "AnyTLS".to_owned(),
        other => format!("Type-{other}"),
    }
}

/// 按优先级自动探测本机 v2rayN 目录及 `guiConfigs\guiNDB.db`
pub fn discover_v2rayn_dir(custom_dir: &str) -> (String, String) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        let s = clean_path_str(&p);
        if s.is_empty() {
            return;
        }
        if !candidates
            .iter()
            .any(|ex| ex.to_string_lossy().eq_ignore_ascii_case(&s))
        {
            candidates.push(PathBuf::from(s));
        }
    };

    if !custom_dir.trim().is_empty() {
        let p = PathBuf::from(custom_dir.trim());
        add(p.clone());
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("guiConfigs"))
            && let Some(par) = p.parent()
        {
            add(par.to_path_buf());
        }
    }

    if let Ok(snap) = snapshot_processes() {
        for (&pid, proc_item) in &snap {
            let nl = proc_item.name.to_ascii_lowercase();
            if (nl == "v2rayn.exe" || nl == "v2rayn")
                && let Some(meta) = inspect_process_opt(pid, &snap, true)
                && !meta.exe.is_empty()
                && let Some(dir) = Path::new(&meta.exe).parent()
            {
                add(dir.to_path_buf());
            }
        }
    }

    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.is_empty()
    {
        add(PathBuf::from(appdata).join("v2rayN"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.is_empty()
    {
        add(PathBuf::from(local).join("v2rayN"));
    }

    for dir in candidates {
        let db = dir.join("guiConfigs").join("guiNDB.db");
        if db.is_file() {
            return (
                dir.to_string_lossy().into_owned(),
                db.to_string_lossy().into_owned(),
            );
        }
        let db_direct = dir.join("guiNDB.db");
        if db_direct.is_file() {
            let parent = dir
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| dir.to_string_lossy().into_owned());
            return (parent, db_direct.to_string_lossy().into_owned());
        }
    }
    (String::new(), String::new())
}

pub fn find_v2rayn_cores(install_dir: &str) -> (String, String) {
    if install_dir.is_empty() {
        return (String::new(), String::new());
    }
    let root = Path::new(install_dir);
    let sb = [
        root.join("bin").join("sing_box").join("sing-box.exe"),
        root.join("bin").join("sing-box").join("sing-box.exe"),
        root.join("sing-box.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .map(|p| p.to_string_lossy().into_owned())
    .unwrap_or_default();

    let xr = [
        root.join("bin").join("xray").join("xray.exe"),
        root.join("xray.exe"),
    ]
    .into_iter()
    .find(|p| p.is_file())
    .map(|p| p.to_string_lossy().into_owned())
    .unwrap_or_default();

    (sb, xr)
}

/// 探测本机常见代理监听端口（用于自定义代理快捷候选）
pub fn detect_local_listening_proxies(v2rayn_port: u16) -> Vec<String> {
    let mut ports = vec![7890u16, 7897, 10808, 10809, 1080, 2080, 20171];
    if v2rayn_port > 0 && !ports.contains(&v2rayn_port) {
        ports.insert(0, v2rayn_port);
    }
    let mut out = Vec::new();
    for p in ports {
        let addr: SocketAddr = format!("127.0.0.1:{p}").parse().unwrap();
        if TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_ok() {
            out.push(format!("http://127.0.0.1:{p}"));
        }
    }
    out
}

/// 通过临时副本只读加载 v2rayN 全量订阅与节点，零锁冲突
pub fn load_v2rayn_profiles_safe(
    db_path: &str,
) -> AppResult<(Vec<V2RayNSubVO>, Vec<V2RayNProfileFull>, String, u16)> {
    let db_p = Path::new(db_path);
    let mut active_id = String::new();
    let mut local_port = 0u16;

    if let Some(cfg_dir) = db_p.parent()
        && let Ok(raw) = fs::read(cfg_dir.join("guiNConfig.json"))
        && let Ok(val) = serde_json::from_slice::<Value>(&raw)
    {
        if let Some(id) = val.get("IndexId").and_then(|v| v.as_str()) {
            active_id = id.trim().to_owned();
        }
        if let Some(p) = val
            .get("Inbound")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|o| o.get("LocalPort"))
            .and_then(|n| n.as_u64())
            && p > 0
            && p <= 65535
        {
            local_port = p as u16;
        }
    }

    let tmp_dir = std::env::temp_dir().join(generate_id("pm_v2ro"));
    fs::create_dir_all(&tmp_dir)
        .map_err(|e| AppError::internal(format!("创建临时目录失败: {e}")))?;

    struct TempCleanup(PathBuf);
    impl Drop for TempCleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = TempCleanup(tmp_dir.clone());

    let tmp_db = tmp_dir.join("guiNDB.db");
    fs::copy(db_p, &tmp_db)
        .map_err(|e| AppError::internal(format!("复制 v2rayN 数据库副本失败: {e}")))?;
    for suffix in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{db_path}{suffix}"));
        if side.is_file() {
            let _ = fs::copy(&side, tmp_dir.join(format!("guiNDB.db{suffix}")));
        }
    }

    let conn = Connection::open_with_flags(&tmp_db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| AppError::internal(format!("打开 SQLite 只读副本失败: {e}")))?;

    // 1. SubItem
    let mut sub_map: HashMap<String, String> = HashMap::new();
    let mut sub_order: HashMap<String, usize> = HashMap::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT Id, COALESCE(Remarks,''), COALESCE(Sort,0) FROM SubItem ORDER BY Sort ASC, Remarks ASC")
        && let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0).unwrap_or_default(),
                row.get::<_, String>(1).unwrap_or_default(),
            ))
        })
    {
        for (idx, r) in rows.flatten().enumerate() {
            let rem = if r.1.trim().is_empty() {
                "未命名订阅".to_owned()
            } else {
                r.1.trim().to_owned()
            };
            sub_map.insert(r.0.clone(), rem);
            sub_order.insert(r.0, idx);
        }
    }

    // 2. ProfileExItem
    let mut ex_delay: HashMap<String, i32> = HashMap::new();
    let mut ex_sort: HashMap<String, i32> = HashMap::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT IndexId, COALESCE(Delay,0), COALESCE(Sort,0) FROM ProfileExItem")
        && let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0).unwrap_or_default(),
                row.get::<_, i32>(1).unwrap_or(0),
                row.get::<_, i32>(2).unwrap_or(0),
            ))
        })
    {
        for (id, delay, sort) in rows.flatten() {
            ex_delay.insert(id.clone(), delay);
            ex_sort.insert(id, sort);
        }
    }

    // 3. 动态探测 ProfileItem 列名（兼容 v6 / v7）
    let mut cols: HashSet<String> = HashSet::new();
    if let Ok(mut stmt) = conn.prepare("PRAGMA table_info(ProfileItem)")
        && let Ok(rows) = stmt.query_map([], |row| row.get::<_, String>(1))
    {
        for name in rows.flatten() {
            cols.insert(name.to_ascii_lowercase());
        }
    }

    let str_col = |name: &str| -> String {
        if cols.contains(&name.to_ascii_lowercase()) {
            format!("CAST(COALESCE({name}, '') AS TEXT)")
        } else {
            "''".to_owned()
        }
    };
    let int_col = |name: &str| -> String {
        if cols.contains(&name.to_ascii_lowercase()) {
            format!("CAST(COALESCE({name}, 0) AS INTEGER)")
        } else {
            "0".to_owned()
        }
    };

    let sql = format!(
        "SELECT {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {} FROM ProfileItem",
        str_col("IndexId"),
        int_col("ConfigType"),
        int_col("CoreType"),
        str_col("Subid"),
        str_col("Remarks"),
        str_col("Address"),
        int_col("Port"),
        str_col("Password"),
        str_col("Username"),
        str_col("Id"),
        int_col("AlterId"),
        str_col("Security"),
        str_col("Network"),
        str_col("HeaderType"),
        str_col("RequestHost"),
        str_col("Path"),
        str_col("StreamSecurity"),
        str_col("AllowInsecure"),
        str_col("Sni"),
        str_col("Alpn"),
        str_col("Fingerprint"),
        str_col("PublicKey"),
        str_col("ShortId"),
        str_col("SpiderX"),
        str_col("Flow"),
        str_col("ProtoExtra"),
        str_col("TransportExtra"),
    );

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| AppError::internal(format!("查询 ProfileItem 失败: {e}")))?;
    let rows = stmt
        .query_map([], |row| {
            let port_i: i32 = row.get(6).unwrap_or(0);
            Ok(V2RayNProfileFull {
                index_id: row.get(0).unwrap_or_default(),
                config_type: row.get(1).unwrap_or(0),
                core_type: row.get(2).unwrap_or(0),
                sub_id: row.get(3).unwrap_or_default(),
                remarks: row.get(4).unwrap_or_default(),
                address: row.get(5).unwrap_or_default(),
                port: port_i.clamp(0, 65535) as u16,
                password: row.get(7).unwrap_or_default(),
                username: row.get(8).unwrap_or_default(),
                id: row.get(9).unwrap_or_default(),
                alter_id: row.get(10).unwrap_or(0),
                security: row.get(11).unwrap_or_default(),
                network: row.get(12).unwrap_or_default(),
                header_type: row.get(13).unwrap_or_default(),
                request_host: row.get(14).unwrap_or_default(),
                path: row.get(15).unwrap_or_default(),
                stream_security: row.get(16).unwrap_or_default(),
                allow_insecure: row.get(17).unwrap_or_default(),
                sni: row.get(18).unwrap_or_default(),
                alpn: row.get(19).unwrap_or_default(),
                fingerprint: row.get(20).unwrap_or_default(),
                public_key: row.get(21).unwrap_or_default(),
                short_id: row.get(22).unwrap_or_default(),
                spider_x: row.get(23).unwrap_or_default(),
                flow: row.get(24).unwrap_or_default(),
                proto_extra: row.get(25).unwrap_or_default(),
                transport_extra: row.get(26).unwrap_or_default(),
                ..Default::default()
            })
        })
        .map_err(|e| AppError::internal(format!("读取节点行失败: {e}")))?;

    let mut profiles = Vec::new();
    let mut sub_counts: HashMap<String, usize> = HashMap::new();

    for mut p in rows.flatten() {
        if p.address.trim().is_empty() || p.port == 0 {
            continue;
        }
        p.sub_name = sub_map.get(&p.sub_id).cloned().unwrap_or_else(|| {
            if p.sub_id.is_empty() {
                "本地/自建".to_owned()
            } else {
                "其他订阅".to_owned()
            }
        });
        if p.remarks.trim().is_empty() {
            p.remarks = format!("{}:{}", p.address, p.port);
        }
        p.cached_delay_ms = ex_delay.get(&p.index_id).copied().unwrap_or(0);
        p.sort_order = ex_sort.get(&p.index_id).copied().unwrap_or(0);
        *sub_counts.entry(p.sub_id.clone()).or_insert(0) += 1;
        profiles.push(p);
    }

    profiles.sort_by(|a, b| {
        let a_act = a.index_id == active_id;
        let b_act = b.index_id == active_id;
        b_act
            .cmp(&a_act)
            .then_with(|| a.sub_name.cmp(&b.sub_name))
            .then_with(|| a.sort_order.cmp(&b.sort_order))
            .then_with(|| a.remarks.cmp(&b.remarks))
    });

    let mut subs: Vec<V2RayNSubVO> = sub_counts
        .into_iter()
        .map(|(sub_id, node_count)| {
            let remarks = sub_map.get(&sub_id).cloned().unwrap_or_else(|| {
                if sub_id.is_empty() {
                    "本地/自建".to_owned()
                } else {
                    "其他订阅".to_owned()
                }
            });
            V2RayNSubVO {
                id: sub_id,
                remarks,
                node_count,
            }
        })
        .collect();
    subs.sort_by(|a, b| {
        let oa = sub_order.get(&a.id).copied().unwrap_or(usize::MAX);
        let ob = sub_order.get(&b.id).copied().unwrap_or(usize::MAX);
        oa.cmp(&ob).then_with(|| a.remarks.cmp(&b.remarks))
    });

    Ok((subs, profiles, active_id, local_port))
}

impl V2RayNProfileFull {
    pub fn to_safe_vo(
        &self,
        active_index_id: &str,
        singbox_ready: bool,
        xray_ready: bool,
    ) -> V2RayNNodeVO {
        let (can_test, reason) = match self.config_type {
            1 | 3 | 4 | 5 | 6 | 10 => {
                if singbox_ready || xray_ready {
                    (true, String::new())
                } else {
                    (false, "未找到 sing-box.exe 或 xray.exe 核心".to_owned())
                }
            }
            7 | 8 | 11 => {
                if singbox_ready {
                    (true, String::new())
                } else {
                    (false, "该协议需要 v2rayN 内置的 sing-box.exe 核心".to_owned())
                }
            }
            other => (
                false,
                format!(
                    "暂不支持隔离运行协议 {}",
                    protocol_name_by_config_type(other)
                ),
            ),
        };
        V2RayNNodeVO {
            index_id: self.index_id.clone(),
            remarks: self.remarks.clone(),
            sub_id: self.sub_id.clone(),
            sub_name: self.sub_name.clone(),
            protocol: protocol_name_by_config_type(self.config_type),
            config_type: self.config_type,
            address: self.address.clone(),
            port: self.port,
            network: self.network.trim().to_owned(),
            security: self.stream_security.trim().to_owned(),
            is_active: !self.index_id.is_empty() && self.index_id == active_index_id,
            cached_delay_ms: self.cached_delay_ms,
            can_isolate_test: can_test,
            unsupported_msg: reason,
        }
    }
}

fn parse_json_str_map(raw: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let t = raw.trim();
    if !t.starts_with('{') {
        return out;
    }
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(t) {
        for (k, v) in map {
            match v {
                Value::String(s) => {
                    out.insert(k, s);
                }
                Value::Number(n) => {
                    out.insert(k, n.to_string());
                }
                Value::Bool(b) => {
                    out.insert(k, b.to_string());
                }
                _ => {}
            }
        }
    }
    out
}

fn pick<'a>(vals: &[&'a str]) -> String {
    for &v in vals {
        let t = v.trim();
        if !t.is_empty() {
            return t.to_owned();
        }
    }
    String::new()
}

/// 生成单节点隔离 sing-box 配置（使用 `mixed` 本地入站同时支持 HTTP 与 SOCKS5）
pub fn build_singbox_config(p: &V2RayNProfileFull, local_port: u16) -> AppResult<Vec<u8>> {
    let proto_extra = parse_json_str_map(&p.proto_extra);
    let trans_extra = parse_json_str_map(&p.transport_extra);
    let get_pe = |k: &str| proto_extra.get(k).map(|s| s.as_str()).unwrap_or("");
    let get_te = |k: &str| trans_extra.get(k).map(|s| s.as_str()).unwrap_or("");

    let secret_id = pick(&[&p.password, &p.id]);
    let sni = pick(&[&p.sni, get_te("Host"), &p.request_host, &p.address]);
    let insecure = matches!(
        p.allow_insecure.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes"
    );
    let fp = p.fingerprint.trim();
    let alpn_list: Vec<String> = p
        .alpn
        .split(',')
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();

    let build_tls = |force_enable: bool| -> Option<Value> {
        let sec = p.stream_security.trim().to_ascii_lowercase();
        if !force_enable && sec != "tls" && sec != "reality" {
            return None;
        }
        let mut obj = serde_json::Map::new();
        obj.insert("enabled".into(), json!(true));
        obj.insert("server_name".into(), json!(sni));
        obj.insert("insecure".into(), json!(insecure));
        if !alpn_list.is_empty() {
            obj.insert("alpn".into(), json!(alpn_list));
        }
        if !fp.is_empty() && !fp.eq_ignore_ascii_case("none") {
            obj.insert("utls".into(), json!({"enabled": true, "fingerprint": fp}));
        }
        if sec == "reality" {
            obj.insert("insecure".into(), json!(false));
            obj.insert(
                "reality".into(),
                json!({
                    "enabled": true,
                    "public_key": p.public_key.trim(),
                    "short_id": p.short_id.trim(),
                }),
            );
            if !obj.contains_key("utls") {
                obj.insert("utls".into(), json!({"enabled": true, "fingerprint": "chrome"}));
            }
        }
        Some(Value::Object(obj))
    };

    let build_transport = || -> Option<Value> {
        let net_t = p.network.trim().to_ascii_lowercase();
        let host = pick(&[get_te("Host"), &p.request_host]);
        let path = pick(&[get_te("Path"), &p.path]);
        match net_t.as_str() {
            "ws" => {
                let mut m = serde_json::Map::new();
                m.insert("type".into(), json!("ws"));
                if !path.is_empty() {
                    m.insert("path".into(), json!(path));
                }
                if !host.is_empty() {
                    m.insert("headers".into(), json!({"Host": host}));
                }
                Some(Value::Object(m))
            }
            "grpc" => {
                let svc = pick(&[get_te("ServiceName"), &path]);
                let mut m = serde_json::Map::new();
                m.insert("type".into(), json!("grpc"));
                if !svc.is_empty() {
                    m.insert("service_name".into(), json!(svc));
                }
                Some(Value::Object(m))
            }
            "httpupgrade" => {
                let mut m = serde_json::Map::new();
                m.insert("type".into(), json!("httpupgrade"));
                if !path.is_empty() {
                    m.insert("path".into(), json!(path));
                }
                if !host.is_empty() {
                    m.insert("host".into(), json!(host));
                }
                Some(Value::Object(m))
            }
            "h2" | "http" => {
                let mut m = serde_json::Map::new();
                m.insert("type".into(), json!("http"));
                if !path.is_empty() {
                    m.insert("path".into(), json!(path));
                }
                if !host.is_empty() {
                    m.insert("host".into(), json!([host]));
                }
                Some(Value::Object(m))
            }
            _ => None,
        }
    };

    let mut out = serde_json::Map::new();
    out.insert("tag".into(), json!("proxy"));
    out.insert("server".into(), json!(p.address));
    out.insert("server_port".into(), json!(p.port));

    match p.config_type {
        1 => {
            out.insert("type".into(), json!("vmess"));
            out.insert("uuid".into(), json!(secret_id));
            out.insert(
                "security".into(),
                json!(pick(&[get_pe("VmessSecurity"), &p.security, "auto"])),
            );
            out.insert("alter_id".into(), json!(p.alter_id));
            if let Some(t) = build_tls(false) {
                out.insert("tls".into(), t);
            }
            if let Some(tr) = build_transport() {
                out.insert("transport".into(), tr);
            }
        }
        3 => {
            out.insert("type".into(), json!("shadowsocks"));
            out.insert(
                "method".into(),
                json!(pick(&[get_pe("SsMethod"), &p.security, "aes-128-gcm"])),
            );
            out.insert("password".into(), json!(secret_id));
        }
        4 => {
            out.insert("type".into(), json!("socks"));
            if !p.username.is_empty() {
                out.insert("username".into(), json!(p.username));
            }
            if !secret_id.is_empty() {
                out.insert("password".into(), json!(secret_id));
            }
        }
        5 => {
            out.insert("type".into(), json!("vless"));
            out.insert("uuid".into(), json!(secret_id));
            let flow = pick(&[get_pe("Flow"), &p.flow]);
            if !flow.is_empty() {
                out.insert("flow".into(), json!(flow));
            }
            if let Some(t) = build_tls(false) {
                out.insert("tls".into(), t);
            }
            if let Some(tr) = build_transport() {
                out.insert("transport".into(), tr);
            }
        }
        6 => {
            out.insert("type".into(), json!("trojan"));
            out.insert("password".into(), json!(secret_id));
            if let Some(t) = build_tls(true) {
                out.insert("tls".into(), t);
            }
            if let Some(tr) = build_transport() {
                out.insert("transport".into(), tr);
            }
        }
        7 => {
            out.insert("type".into(), json!("hysteria2"));
            out.insert("password".into(), json!(secret_id));
            let sal = get_pe("SalamanderPass").trim();
            if !sal.is_empty() {
                out.insert("obfs".into(), json!({"type": "salamander", "password": sal}));
            }
            if let Some(t) = build_tls(true) {
                out.insert("tls".into(), t);
            }
        }
        8 => {
            out.insert("type".into(), json!("tuic"));
            out.insert("uuid".into(), json!(pick(&[&p.username, &p.id])));
            out.insert("password".into(), json!(secret_id));
            out.insert(
                "congestion_control".into(),
                json!(pick(&[get_pe("CongestionControl"), "bbr"])),
            );
            if let Some(t) = build_tls(true) {
                out.insert("tls".into(), t);
            }
        }
        10 => {
            out.insert("type".into(), json!("http"));
            if !p.username.is_empty() {
                out.insert("username".into(), json!(p.username));
            }
            if !secret_id.is_empty() {
                out.insert("password".into(), json!(secret_id));
            }
            if let Some(t) = build_tls(false) {
                out.insert("tls".into(), t);
            }
        }
        11 => {
            out.insert("type".into(), json!("anytls"));
            out.insert("password".into(), json!(secret_id));
            if let Some(t) = build_tls(true) {
                out.insert("tls".into(), t);
            }
        }
        other => {
            return Err(AppError::validation(format!(
                "暂不支持通过 sing-box 隔离运行协议: {}",
                protocol_name_by_config_type(other)
            )));
        }
    }

    let cfg = json!({
        "log": { "level": "error" },
        "inbounds": [{
            "type": "mixed",
            "tag": "mixed-in",
            "listen": "127.0.0.1",
            "listen_port": local_port
        }],
        "outbounds": [Value::Object(out)]
    });
    serde_json::to_vec_pretty(&cfg)
        .map_err(|e| AppError::internal(format!("序列化 sing-box 配置失败: {e}")))
}

pub struct IsolatedProxyGuard {
    pub proxy_url: String,
    pub job: Arc<ManagedJob>,
    child: Option<Child>,
    tmp_dir: PathBuf,
}

impl Drop for IsolatedProxyGuard {
    fn drop(&mut self) {
        self.job.terminate_and_close();
        if let Some(mut c) = self.child.take() {
            let _ = c.wait();
        }
        let _ = fs::remove_dir_all(&self.tmp_dir);
    }
}

/// 拉起受 JobObject 托管的临时 sing-box 实例，返回本地代理句柄（Drop 自动全清理）
pub fn start_isolated_singbox(
    singbox_bin: &str,
    profile: &V2RayNProfileFull,
) -> AppResult<IsolatedProxyGuard> {
    if singbox_bin.is_empty() {
        return Err(AppError::validation(
            "未检测到 v2rayN 内置的 sing-box.exe，无法隔离运行节点",
        ));
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| AppError::internal(format!("分配本地空闲端口失败: {e}")))?;
    let local_port = listener
        .local_addr()
        .map_err(|e| AppError::internal(format!("获取空闲端口失败: {e}")))?
        .port();
    drop(listener);

    let cfg_bytes = build_singbox_config(profile, local_port)?;
    let tmp_dir = std::env::temp_dir().join(generate_id("pm_iso"));
    fs::create_dir_all(&tmp_dir)
        .map_err(|e| AppError::internal(format!("创建隔离运行目录失败: {e}")))?;
    let cfg_path = tmp_dir.join("config.json");
    fs::write(&cfg_path, cfg_bytes)
        .map_err(|e| AppError::internal(format!("写入隔离代理配置失败: {e}")))?;

    let job = Arc::new(ManagedJob::create_kill_on_close()?);
    let mut cmd = Command::new(singbox_bin);
    cmd.args(["run", "-c", &cfg_path.to_string_lossy()]);
    if let Some(dir) = Path::new(singbox_bin).parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::null());
    configure_silent_command(&mut cmd);

    let child = cmd.spawn().map_err(|e| {
        job.terminate_and_close();
        let _ = fs::remove_dir_all(&tmp_dir);
        AppError::internal(format!("启动临时 sing-box 核心失败: {e}"))
    })?;
    let pid = child.id();
    let _ = job.assign_process(pid);

    let guard = IsolatedProxyGuard {
        proxy_url: format!("http://127.0.0.1:{local_port}"),
        job,
        child: Some(child),
        tmp_dir,
    };

    let addr: SocketAddr = format!("127.0.0.1:{local_port}").parse().unwrap();
    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok() {
            return Ok(guard);
        }
        if !process_exists(pid) {
            return Err(AppError::validation("节点临时核心启动后异常退出，请检查节点配置"));
        }
        std::thread::sleep(Duration::from_millis(60));
    }

    Err(AppError::validation("等待隔离代理核心监听就绪超时"))
}
