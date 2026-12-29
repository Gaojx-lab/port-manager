use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use chrono::Local;
use regex::Regex;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{AppError, AppResult, default_data_dir};
use crate::model::{
    PurityBatchProgressVO, PurityBatchRequest, PurityCheckRequest, PurityConfigVO,
    PurityDNSCheckVO, PurityDeductionVO, PurityReportVO, PurityServiceCheckVO,
    PuritySourceResultVO, SavePurityConfigRequest, V2RayNInventoryVO,
};
use crate::store_util::{generate_id, write_json_atomic};
use crate::v2rayn::{
    detect_local_listening_proxies, discover_v2rayn_dir, find_v2rayn_cores,
    load_v2rayn_profiles_safe, protocol_name_by_config_type, start_isolated_singbox,
};
use crate::win_dpapi::{protect_secret, unprotect_secret};
use crate::win_job::ManagedJob;
use crate::win_proxy::get_system_proxy_info;

const DEFAULT_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
const PROBE_TIMEOUT: Duration = Duration::from_secs(7);

fn re_youtube_country() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#""GL":"([A-Z]{2})""#).unwrap())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PersistedPurityConfig {
    v2rayn_dir: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    abuseipdb_key_cipher: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    ipqs_key_cipher: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    custom_proxy_url: String,
}

pub struct PurityStore {
    file_path: PathBuf,
    cfg: RwLock<PersistedPurityConfig>,
}

impl PurityStore {
    pub fn new(custom_dir: Option<PathBuf>) -> Self {
        let dir = custom_dir.unwrap_or_else(default_data_dir);
        let file_path = dir.join("purity_config.json");
        let cfg = fs::read(&file_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<PersistedPurityConfig>(&b).ok())
            .unwrap_or_default();
        Self {
            file_path,
            cfg: RwLock::new(cfg),
        }
    }

    pub fn get_config_vo(&self) -> PurityConfigVO {
        let cfg = self.cfg.read().unwrap_or_else(|e| e.into_inner());
        let abuse_plain = unprotect_secret(&cfg.abuseipdb_key_cipher).unwrap_or_default();
        let ipqs_plain = unprotect_secret(&cfg.ipqs_key_cipher).unwrap_or_default();
        PurityConfigVO {
            v2rayn_dir: cfg.v2rayn_dir.clone(),
            has_abuseipdb_key: !abuse_plain.trim().is_empty(),
            abuseipdb_key_masked: mask_secret(&abuse_plain),
            has_ipqs_key: !ipqs_plain.trim().is_empty(),
            ipqs_key_masked: mask_secret(&ipqs_plain),
            custom_proxy_url: cfg.custom_proxy_url.clone(),
        }
    }

    pub fn save_config(&self, req: SavePurityConfigRequest) -> AppResult<PurityConfigVO> {
        let mut cfg = self.cfg.write().unwrap_or_else(|e| e.into_inner());
        cfg.v2rayn_dir = req.v2rayn_dir.trim().to_owned();
        cfg.custom_proxy_url = req.custom_proxy_url.trim().to_owned();

        if req.clear_abuse_key {
            cfg.abuseipdb_key_cipher.clear();
        } else if !req.abuseipdb_key.trim().is_empty() {
            cfg.abuseipdb_key_cipher = protect_secret(req.abuseipdb_key.trim())?;
        }
        if req.clear_ipqs_key {
            cfg.ipqs_key_cipher.clear();
        } else if !req.ipqs_key.trim().is_empty() {
            cfg.ipqs_key_cipher = protect_secret(req.ipqs_key.trim())?;
        }
        write_json_atomic(&self.file_path, &*cfg)?;
        drop(cfg);
        Ok(self.get_config_vo())
    }

    pub fn get_secrets(&self) -> (String, String) {
        let cfg = self.cfg.read().unwrap_or_else(|e| e.into_inner());
        let a = unprotect_secret(&cfg.abuseipdb_key_cipher)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let i = unprotect_secret(&cfg.ipqs_key_cipher)
            .unwrap_or_default()
            .trim()
            .to_owned();
        (a, i)
    }

    pub fn get_v2rayn_dir(&self) -> String {
        self.cfg
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .v2rayn_dir
            .trim()
            .to_owned()
    }
}

fn mask_secret(plain: &str) -> String {
    let t = plain.trim();
    if t.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = t.chars().collect();
    if chars.len() <= 8 {
        return "****".to_owned();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

/// 代理节点纯度检测与 v2rayN 全量节点隔离评测管理器
pub struct PurityManager {
    store: PurityStore,
    active_jobs: Mutex<Vec<Arc<ManagedJob>>>,
    batch_cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl PurityManager {
    pub fn new(custom_dir: Option<PathBuf>) -> Self {
        Self {
            store: PurityStore::new(custom_dir),
            active_jobs: Mutex::new(Vec::new()),
            batch_cancels: Mutex::new(HashMap::new()),
        }
    }

    pub fn get_config(&self) -> PurityConfigVO {
        self.store.get_config_vo()
    }

    pub fn save_config(&self, req: SavePurityConfigRequest) -> AppResult<PurityConfigVO> {
        self.store.save_config(req)
    }

    pub fn shutdown_all(&self) {
        if let Ok(mut map) = self.batch_cancels.lock() {
            for (_, flag) in map.drain() {
                flag.store(true, Ordering::Relaxed);
            }
        }
        if let Ok(mut jobs) = self.active_jobs.lock() {
            for j in jobs.drain(..) {
                j.terminate_and_close();
            }
        }
    }

    pub fn get_v2rayn_inventory(&self) -> V2RayNInventoryVO {
        let sys_proxy = get_system_proxy_info();
        let (install_dir, db_path) = discover_v2rayn_dir(&self.store.get_v2rayn_dir());
        let mut inv = V2RayNInventoryVO {
            detected: !db_path.is_empty(),
            install_dir: install_dir.clone(),
            db_path: db_path.clone(),
            system_proxy_on: sys_proxy.enabled,
            system_proxy_url: sys_proxy.http_url,
            ..Default::default()
        };
        if db_path.is_empty() {
            inv.detected_proxies = detect_local_listening_proxies(0);
            return inv;
        }
        let (sb_bin, xr_bin) = find_v2rayn_cores(&install_dir);
        inv.singbox_ready = !sb_bin.is_empty();
        inv.xray_ready = !xr_bin.is_empty();

        match load_v2rayn_profiles_safe(&db_path) {
            Ok((subs, profiles, active_id, local_port)) => {
                inv.active_index_id = active_id.clone();
                inv.local_port = local_port;
                inv.subscriptions = subs;
                inv.detected_proxies = detect_local_listening_proxies(local_port);
                let mut nodes = Vec::with_capacity(profiles.len());
                for p in &profiles {
                    let vo = p.to_safe_vo(&active_id, inv.singbox_ready, inv.xray_ready);
                    if vo.is_active {
                        inv.active_remarks = vo.remarks.clone();
                    }
                    nodes.push(vo);
                }
                inv.nodes = nodes;
            }
            Err(e) => {
                inv.error = e.message;
                inv.detected_proxies = detect_local_listening_proxies(0);
            }
        }
        inv
    }

    /// 执行单次完整的代理节点纯度检测
    pub fn run_check(&self, req: &PurityCheckRequest) -> AppResult<PurityReportVO> {
        let started = Instant::now();
        let mode = {
            let m = req.mode.trim().to_ascii_lowercase();
            if m.is_empty() { "system".to_owned() } else { m }
        };

        let mut report = PurityReportVO {
            checked_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
            mode: mode.clone(),
            ..Default::default()
        };

        let mut _iso_guard = None;
        let effective_proxy: Option<String>;

        match mode.as_str() {
            "system" => {
                let sys = get_system_proxy_info();
                if sys.enabled && !sys.http_url.is_empty() {
                    effective_proxy = Some(sys.http_url.clone());
                    report.target_label = format!("系统代理 ({})", sys.server);
                    report.proxy_used = sys.http_url;
                } else {
                    effective_proxy = None;
                    report.target_label = "系统代理（未开启，当前走直连）".to_owned();
                    report.proxy_used = "直连".to_owned();
                }
            }
            "direct" => {
                effective_proxy = None;
                report.target_label = "本地直连基准".to_owned();
                report.proxy_used = "直连".to_owned();
            }
            "custom" => {
                let norm = normalize_proxy_url(&req.proxy_url)?;
                effective_proxy = Some(norm.clone());
                report.target_label = format!("自定义代理 ({norm})");
                report.proxy_used = norm;
            }
            "v2rayn_node" => {
                let node_id = req.v2rayn_node_id.trim();
                if node_id.is_empty() {
                    return Err(AppError::validation("请选择要测试的 v2rayN 节点"));
                }
                let (install_dir, db_path) = discover_v2rayn_dir(&self.store.get_v2rayn_dir());
                if db_path.is_empty() {
                    return Err(AppError::validation(
                        "未检测到本机 v2rayN 数据库 (guiNDB.db)，请先指定 v2rayN 目录",
                    ));
                }
                let (sb_bin, _) = find_v2rayn_cores(&install_dir);
                let (_, profiles, _, _) = load_v2rayn_profiles_safe(&db_path)?;
                let target = profiles
                    .into_iter()
                    .find(|p| p.index_id == node_id)
                    .ok_or_else(|| {
                        AppError::validation("未在 v2rayN 数据库中找到该节点，请刷新后重试")
                    })?;

                report.node_id = target.index_id.clone();
                report.target_label = format!(
                    "[{}] {}",
                    protocol_name_by_config_type(target.config_type),
                    target.remarks
                );

                match start_isolated_singbox(&sb_bin, &target) {
                    Ok(guard) => {
                        if let Ok(mut jobs) = self.active_jobs.lock() {
                            jobs.push(Arc::clone(&guard.job));
                        }
                        report.proxy_used = format!(
                            "隔离实例 {} ({}:{})",
                            guard.proxy_url, target.address, target.port
                        );
                        effective_proxy = Some(guard.proxy_url.clone());
                        _iso_guard = Some(guard);
                    }
                    Err(e) => {
                        report.elapsed_ms = started.elapsed().as_millis() as i64;
                        report.error = e.message;
                        report.verdict = "节点隔离启动失败".to_owned();
                        report.grade = "D".to_owned();
                        return Ok(report);
                    }
                }
            }
            other => return Err(AppError::validation(format!("不支持的检测模式: {other}"))),
        }

        let client = build_http_client(effective_proxy.as_deref(), PROBE_TIMEOUT)?;
        let direct_client = if req.include_direct && mode != "direct" {
            build_http_client(None, Duration::from_secs(4)).ok()
        } else {
            None
        };

        // 并发采集：5 路免 Key IP 情报 + IPv4/IPv6 + DNS 泄漏 + 直连基准 + 12 项平台探测
        let (
            sources,
            cf_colo,
            cf_warp,
            cf_loc,
            exit_v4,
            exit_v6,
            direct_v4,
            direct_v6,
            mut dns_res,
            services,
        ) = std::thread::scope(|s| {
            let cli_ref = &client;
            let h_ipq = s.spawn(move || fetch_ipquery(cli_ref));
            let h_ipapi = s.spawn(move || fetch_ipapicom(cli_ref));
            let h_ipwho = s.spawn(move || fetch_ipwhois(cli_ref));
            let h_ipapiis = s.spawn(move || fetch_ipapiis(cli_ref));
            let h_cf = s.spawn(move || fetch_cloudflare_trace(cli_ref));
            let h_v4 = s.spawn(move || fetch_simple_ip(cli_ref, "https://api4.ipify.org?format=json"));
            let h_v6 = s.spawn(move || fetch_simple_ip(cli_ref, "https://api6.ipify.org?format=json"));
            let h_dns = s.spawn(move || check_dns_leak(cli_ref));

            let h_dv4 = direct_client.as_ref().map(|dc| {
                s.spawn(move || {
                    let ip = fetch_simple_ip(dc, "https://api4.ipify.org?format=json");
                    if ip.is_empty() {
                        fetch_simple_ip(dc, "http://ip-api.com/json/?fields=query")
                    } else {
                        ip
                    }
                })
            });
            let h_dv6 = direct_client
                .as_ref()
                .map(|dc| s.spawn(move || fetch_simple_ip(dc, "https://api6.ipify.org?format=json")));

            let svc_handles: Vec<_> = if !req.skip_services {
                SERVICE_PROBES
                    .iter()
                    .map(|&probe| s.spawn(move || probe(cli_ref)))
                    .collect()
            } else {
                Vec::new()
            };

            let mut srcs = vec![
                h_ipq.join().unwrap_or_default(),
                h_ipapi.join().unwrap_or_default(),
                h_ipwho.join().unwrap_or_default(),
                h_ipapiis.join().unwrap_or_default(),
            ];
            let (cf_sr, colo, warp, loc) = h_cf.join().unwrap_or_default();
            srcs.push(cf_sr);

            let v4 = h_v4.join().unwrap_or_default();
            let v6 = h_v6.join().unwrap_or_default();
            let dns = h_dns.join().unwrap_or_default();
            let dv4 = h_dv4.and_then(|h| h.join().ok()).unwrap_or_default();
            let dv6 = h_dv6.and_then(|h| h.join().ok()).unwrap_or_default();
            let svcs: Vec<PurityServiceCheckVO> = svc_handles
                .into_iter()
                .filter_map(|h| h.join().ok())
                .collect();

            (srcs, colo, warp, loc, v4, v6, dv4, dv6, dns, svcs)
        });

        fuse_ip_profile(
            &mut report,
            sources,
            &exit_v4,
            &exit_v6,
            &direct_v4,
            &direct_v6,
            &cf_colo,
            &cf_warp,
            &cf_loc,
        );

        // 可选 DPAPI 加密商业威胁情报源
        let (abuse_key, ipqs_key) = self.store.get_secrets();
        let target_ip = if !report.exit_ipv4.is_empty() {
            report.exit_ipv4.clone()
        } else {
            report.exit_ipv6.clone()
        };
        if !target_ip.is_empty() && (!abuse_key.is_empty() || !ipqs_key.is_empty()) {
            if !abuse_key.is_empty() {
                let (sr, sc) = fetch_abuseipdb(&client, &target_ip, &abuse_key);
                report.sources.push(sr);
                if let Some(score) = sc {
                    report.abuseipdb_score = Some(score);
                    if score >= 25 {
                        report.is_abuser = true;
                    }
                }
            }
            if !ipqs_key.is_empty() {
                let (sr, fraud) = fetch_ipqs(&client, &target_ip, &ipqs_key);
                report.sources.push(sr);
                if let Some(f) = fraud {
                    report.ipqs_fraud_score = Some(f);
                    if f > report.risk_score {
                        report.risk_score = f;
                    }
                }
            }
        }

        finalize_dns_leak_check(&mut dns_res, &report.country_code, &report.country);
        report.dns_check = dns_res;
        report.services = services;

        compute_purity_score(&mut report);
        report.elapsed_ms = started.elapsed().as_millis() as i64;
        Ok(report)
    }

    /// 受控并发批量评测多个 v2rayN 节点（后台线程执行并通过回调回传实时进度）
    pub fn start_batch_check(
        self: &Arc<Self>,
        req: PurityBatchRequest,
        on_progress: Arc<dyn Fn(PurityBatchProgressVO) + Send + Sync>,
    ) -> AppResult<String> {
        if req.node_ids.is_empty() {
            return Err(AppError::validation("请至少勾选 1 个 v2rayN 节点"));
        }
        let concurrency = req.concurrency.clamp(1, 3);
        let task_id = generate_id("purity");
        let cancel_flag = Arc::new(AtomicBool::new(false));
        self.batch_cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task_id.clone(), Arc::clone(&cancel_flag));

        let mgr = Arc::clone(self);
        let tid = task_id.clone();
        let total = req.node_ids.len();
        let node_ids = req.node_ids;
        let skip_services = req.skip_services;

        std::thread::spawn(move || {
            let queue = Arc::new(Mutex::new(node_ids.into_iter()));
            let completed = Arc::new(Mutex::new(0usize));

            let mut workers = Vec::with_capacity(concurrency);
            for _ in 0..concurrency {
                let mgr_w = Arc::clone(&mgr);
                let q_w = Arc::clone(&queue);
                let comp_w = Arc::clone(&completed);
                let cancel_w = Arc::clone(&cancel_flag);
                let cb_w = Arc::clone(&on_progress);
                let tid_w = tid.clone();

                workers.push(std::thread::spawn(move || {
                    loop {
                        if cancel_w.load(Ordering::Relaxed) {
                            break;
                        }
                        let next_id = q_w.lock().ok().and_then(|mut it| it.next());
                        let Some(id) = next_id else {
                            break;
                        };
                        let rep = match mgr_w.run_check(&PurityCheckRequest {
                            mode: "v2rayn_node".to_owned(),
                            proxy_url: String::new(),
                            v2rayn_node_id: id.clone(),
                            skip_services,
                            include_direct: false,
                        }) {
                            Ok(r) => r,
                            Err(e) => PurityReportVO {
                                checked_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
                                mode: "v2rayn_node".to_owned(),
                                node_id: id,
                                grade: "D".to_owned(),
                                verdict: "节点测试失败".to_owned(),
                                error: e.message,
                                ..Default::default()
                            },
                        };
                        let cur = {
                            let mut c = comp_w.lock().unwrap_or_else(|e| e.into_inner());
                            *c += 1;
                            *c
                        };
                        cb_w(PurityBatchProgressVO {
                            task_id: tid_w.clone(),
                            total,
                            completed: cur,
                            current: rep.target_label.clone(),
                            done: false,
                            canceled: cancel_w.load(Ordering::Relaxed),
                            report: Some(rep),
                        });
                    }
                }));
            }

            for w in workers {
                let _ = w.join();
            }

            let final_done = *completed.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(mut map) = mgr.batch_cancels.lock() {
                map.remove(&tid);
            }
            on_progress(PurityBatchProgressVO {
                task_id: tid,
                total,
                completed: final_done,
                current: String::new(),
                done: true,
                canceled: cancel_flag.load(Ordering::Relaxed),
                report: None,
            });
        });

        Ok(task_id)
    }

    pub fn cancel_batch(&self, task_id: &str) -> bool {
        if let Ok(map) = self.batch_cancels.lock()
            && let Some(flag) = map.get(task_id)
        {
            flag.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }
}

pub fn normalize_proxy_url(raw: &str) -> AppResult<String> {
    let mut s = raw.trim().to_owned();
    if s.is_empty() {
        return Err(AppError::validation("代理地址不能为空"));
    }
    if !s.contains("://") {
        s = format!("http://{s}");
    }
    let parsed = url::Url::parse(&s).map_err(|_| {
        AppError::validation(
            "代理地址格式无效，请使用如 http://127.0.0.1:7890 或 socks5://127.0.0.1:10808",
        )
    })?;
    if parsed.host_str().unwrap_or("").is_empty() {
        return Err(AppError::validation("代理地址缺少主机名或端口"));
    }
    let scheme = parsed.scheme().to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h") {
        return Err(AppError::validation(format!(
            "不支持的代理协议: {scheme}（仅支持 http / https / socks5）"
        )));
    }
    Ok(parsed.to_string())
}

fn build_http_client(proxy_url: Option<&str>, timeout: Duration) -> AppResult<Client> {
    let mut builder = Client::builder()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(5))
        .user_agent(DEFAULT_USER_AGENT)
        .no_proxy();
    if let Some(p) = proxy_url {
        let proxy = reqwest::Proxy::all(p)
            .map_err(|e| AppError::validation(format!("构造代理配置失败: {e}")))?;
        builder = builder.proxy(proxy);
    }
    builder
        .build()
        .map_err(|e| AppError::internal(format!("构造 HTTP 客户端失败: {e}")))
}

fn do_json_get(
    cli: &Client,
    url: &str,
    headers: &[(&str, &str)],
) -> (Option<Value>, i64, Result<(), String>) {
    let t0 = Instant::now();
    let mut req = cli.get(url).header("Accept", "application/json");
    for &(k, v) in headers {
        req = req.header(k, v);
    }
    match req.send() {
        Ok(resp) => {
            let ms = t0.elapsed().as_millis() as i64;
            let status = resp.status();
            if !status.is_success() {
                return (None, ms, Err(format!("HTTP {}", status.as_u16())));
            }
            match resp.json::<Value>() {
                Ok(val) => (Some(val), ms, Ok(())),
                Err(e) => (None, ms, Err(e.to_string())),
            }
        }
        Err(e) => (None, t0.elapsed().as_millis() as i64, Err(e.to_string())),
    }
}

fn jstr(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn jbool(v: &Value, key: &str) -> bool {
    v.get(key).and_then(|x| x.as_bool()).unwrap_or(false)
}

fn fetch_simple_ip(cli: &Client, url: &str) -> String {
    let (val, _, _) = do_json_get(cli, url, &[]);
    if let Some(v) = val {
        let ip = jstr(&v, "ip");
        if !ip.is_empty() {
            return ip;
        }
        return jstr(&v, "query");
    }
    String::new()
}

fn fetch_ipquery(cli: &Client) -> PuritySourceResultVO {
    let mut sr = PuritySourceResultVO {
        source: "ipquery.io".to_owned(),
        ..Default::default()
    };
    let (val, ms, res) = do_json_get(cli, "https://api.ipquery.io/?format=json", &[]);
    sr.latency_ms = ms;
    let Some(v) = val else {
        sr.error = res.err().unwrap_or_else(|| "未返回有效 IP".to_owned());
        return sr;
    };
    let ip = jstr(&v, "ip");
    if ip.is_empty() {
        sr.error = "未返回有效 IP".to_owned();
        return sr;
    }
    sr.ok = true;
    sr.ip = ip;
    if let Some(loc) = v.get("location") {
        sr.country = jstr(loc, "country");
        sr.country_code = jstr(loc, "country_code").to_ascii_uppercase();
    }
    if let Some(isp) = v.get("isp") {
        sr.asn = jstr(isp, "asn");
        let org = jstr(isp, "org");
        sr.org = if org.is_empty() { jstr(isp, "isp") } else { org };
    }
    if let Some(risk) = v.get("risk") {
        sr.is_mobile = jbool(risk, "is_mobile");
        sr.is_vpn = jbool(risk, "is_vpn");
        sr.is_tor = jbool(risk, "is_tor");
        sr.is_proxy = jbool(risk, "is_proxy");
        sr.is_datacenter = jbool(risk, "is_datacenter");
        if let Some(sc) = risk.get("risk_score").and_then(|x| x.as_i64()) {
            sr.risk_score = Some(sc as i32);
        }
    }
    sr.network_type = if sr.is_datacenter {
        "datacenter"
    } else if sr.is_mobile {
        "mobile"
    } else {
        "residential"
    }
    .to_owned();
    sr
}

fn fetch_ipapicom(cli: &Client) -> PuritySourceResultVO {
    let mut sr = PuritySourceResultVO {
        source: "ip-api.com".to_owned(),
        ..Default::default()
    };
    let (val, ms, res) = do_json_get(
        cli,
        "http://ip-api.com/json/?fields=status,country,countryCode,regionName,city,isp,org,as,mobile,proxy,hosting,query",
        &[],
    );
    sr.latency_ms = ms;
    let Some(v) = val else {
        sr.error = res.err().unwrap_or_else(|| "接口返回失败".to_owned());
        return sr;
    };
    let ip = jstr(&v, "query");
    if jstr(&v, "status") != "success" || ip.is_empty() {
        sr.error = "接口返回失败".to_owned();
        return sr;
    }
    sr.ok = true;
    sr.ip = ip;
    sr.country = jstr(&v, "country");
    sr.country_code = jstr(&v, "countryCode").to_ascii_uppercase();
    sr.asn = jstr(&v, "as");
    let org = jstr(&v, "org");
    sr.org = if org.is_empty() { jstr(&v, "isp") } else { org };
    sr.is_mobile = jbool(&v, "mobile");
    sr.is_proxy = jbool(&v, "proxy");
    sr.is_datacenter = jbool(&v, "hosting");
    sr.network_type = if sr.is_datacenter {
        "datacenter"
    } else if sr.is_mobile {
        "mobile"
    } else {
        "residential"
    }
    .to_owned();
    sr
}

fn fetch_ipwhois(cli: &Client) -> PuritySourceResultVO {
    let mut sr = PuritySourceResultVO {
        source: "ipwho.is".to_owned(),
        ..Default::default()
    };
    let (val, ms, res) = do_json_get(cli, "https://ipwho.is/", &[]);
    sr.latency_ms = ms;
    let Some(v) = val else {
        sr.error = res.err().unwrap_or_else(|| "查询未成功".to_owned());
        return sr;
    };
    let ip = jstr(&v, "ip");
    if !jbool(&v, "success") || ip.is_empty() {
        sr.error = "查询未成功".to_owned();
        return sr;
    }
    sr.ok = true;
    sr.ip = ip;
    sr.country = jstr(&v, "country");
    sr.country_code = jstr(&v, "country_code").to_ascii_uppercase();
    if let Some(conn) = v.get("connection") {
        if let Some(asn) = conn.get("asn").and_then(|x| x.as_i64())
            && asn > 0
        {
            sr.asn = format!("AS{asn}");
        }
        let org = jstr(conn, "org");
        sr.org = if org.is_empty() { jstr(conn, "isp") } else { org };
    }
    sr
}

fn fetch_ipapiis(cli: &Client) -> PuritySourceResultVO {
    let mut sr = PuritySourceResultVO {
        source: "ipapi.is".to_owned(),
        ..Default::default()
    };
    let (val, ms, res) = do_json_get(cli, "https://api.ipapi.is/", &[]);
    sr.latency_ms = ms;
    let Some(v) = val else {
        sr.error = res.err().unwrap_or_else(|| "未返回有效 IP".to_owned());
        return sr;
    };
    let ip = jstr(&v, "ip");
    if ip.is_empty() {
        sr.error = "未返回有效 IP".to_owned();
        return sr;
    }
    sr.ok = true;
    sr.ip = ip;
    sr.is_datacenter = jbool(&v, "is_datacenter");
    sr.is_proxy = jbool(&v, "is_proxy");
    sr.is_vpn = jbool(&v, "is_vpn");
    sr.is_tor = jbool(&v, "is_tor");
    sr.is_abuser = jbool(&v, "is_abuser");
    sr.is_mobile = jbool(&v, "is_mobile");
    if let Some(loc) = v.get("location") {
        sr.country = jstr(loc, "country");
        sr.country_code = jstr(loc, "country_code").to_ascii_uppercase();
    }
    if let Some(asn_obj) = v.get("asn")
        && let Some(n) = asn_obj.get("asn").and_then(|x| x.as_i64())
        && n > 0
    {
        sr.asn = format!("AS{n}");
    }
    let comp_name = v.get("company").map(|c| jstr(c, "name")).unwrap_or_default();
    let asn_org = v.get("asn").map(|a| jstr(a, "org")).unwrap_or_default();
    sr.org = if !comp_name.is_empty() { comp_name } else { asn_org };
    let ctype = v
        .get("company")
        .map(|c| jstr(c, "type"))
        .filter(|s| !s.is_empty())
        .or_else(|| v.get("asn").map(|a| jstr(a, "type")))
        .unwrap_or_default()
        .to_ascii_lowercase();
    sr.network_type = match ctype.as_str() {
        "hosting" => "datacenter".to_owned(),
        "isp" => "residential".to_owned(),
        "business" => "business".to_owned(),
        _ if sr.is_datacenter => "datacenter".to_owned(),
        _ if sr.is_mobile => "mobile".to_owned(),
        _ => String::new(),
    };
    sr
}

fn fetch_cloudflare_trace(cli: &Client) -> (PuritySourceResultVO, String, String, String) {
    let mut sr = PuritySourceResultVO {
        source: "Cloudflare".to_owned(),
        ..Default::default()
    };
    let t0 = Instant::now();
    match cli.get("https://www.cloudflare.com/cdn-cgi/trace").send() {
        Ok(resp) => {
            sr.latency_ms = t0.elapsed().as_millis() as i64;
            let code = resp.status().as_u16();
            let body = resp.text().unwrap_or_default();
            let kv = parse_trace_kv(&body);
            let ip = kv.get("ip").cloned().unwrap_or_default();
            if ip.is_empty() {
                sr.error = format!("HTTP {code}");
                return (sr, String::new(), String::new(), String::new());
            }
            let loc = kv.get("loc").cloned().unwrap_or_default().to_ascii_uppercase();
            let colo = kv.get("colo").cloned().unwrap_or_default();
            let warp = kv.get("warp").cloned().unwrap_or_default();
            sr.ok = true;
            sr.ip = ip;
            sr.country_code = loc.clone();
            (sr, colo, warp, loc)
        }
        Err(e) => {
            sr.latency_ms = t0.elapsed().as_millis() as i64;
            sr.error = e.to_string();
            (sr, String::new(), String::new(), String::new())
        }
    }
}

fn parse_trace_kv(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.trim().split_once('=') {
            out.insert(k.trim().to_owned(), v.trim().to_owned());
        }
    }
    out
}

fn fetch_abuseipdb(cli: &Client, ip: &str, api_key: &str) -> (PuritySourceResultVO, Option<i32>) {
    let mut sr = PuritySourceResultVO {
        source: "AbuseIPDB".to_owned(),
        ..Default::default()
    };
    let url = format!("https://api.abuseipdb.com/api/v2/check?ipAddress={ip}&maxAgeInDays=90");
    let (val, ms, res) = do_json_get(cli, &url, &[("Key", api_key)]);
    sr.latency_ms = ms;
    let Some(v) = val else {
        sr.error = res.err().unwrap_or_else(|| "查询失败".to_owned());
        return (sr, None);
    };
    let Some(data) = v.get("data") else {
        sr.error = "缺少 data 字段".to_owned();
        return (sr, None);
    };
    sr.ok = true;
    sr.ip = {
        let a = jstr(data, "ipAddress");
        if a.is_empty() { ip.to_owned() } else { a }
    };
    sr.country_code = jstr(data, "countryCode");
    sr.org = jstr(data, "isp");
    sr.is_tor = jbool(data, "isTor");
    let sc = data
        .get("abuseConfidenceScore")
        .and_then(|x| x.as_i64())
        .unwrap_or(0) as i32;
    sr.risk_score = Some(sc);
    if sc >= 25 {
        sr.is_abuser = true;
    }
    if jstr(data, "usageType")
        .to_ascii_lowercase()
        .contains("data center")
    {
        sr.is_datacenter = true;
        sr.network_type = "datacenter".to_owned();
    }
    (sr, Some(sc))
}

fn fetch_ipqs(cli: &Client, ip: &str, api_key: &str) -> (PuritySourceResultVO, Option<i32>) {
    let mut sr = PuritySourceResultVO {
        source: "IPQualityScore".to_owned(),
        ..Default::default()
    };
    let url = format!("https://ipqualityscore.com/api/json/ip/{api_key}/{ip}?strictness=1");
    let (val, ms, res) = do_json_get(cli, &url, &[]);
    sr.latency_ms = ms;
    let Some(v) = val else {
        sr.error = res.err().unwrap_or_else(|| "查询失败".to_owned());
        return (sr, None);
    };
    if !jbool(&v, "success") {
        sr.error = {
            let m = jstr(&v, "message");
            if m.is_empty() { "查询失败".to_owned() } else { m }
        };
        return (sr, None);
    }
    sr.ok = true;
    sr.ip = ip.to_owned();
    sr.country_code = jstr(&v, "country_code");
    sr.org = jstr(&v, "ISP");
    sr.is_proxy = jbool(&v, "proxy");
    sr.is_vpn = jbool(&v, "vpn");
    sr.is_tor = jbool(&v, "tor");
    sr.is_mobile = jbool(&v, "mobile");
    sr.is_abuser = jbool(&v, "recent_abuse");
    let sc = v.get("fraud_score").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
    sr.risk_score = Some(sc);
    (sr, Some(sc))
}

fn check_dns_leak(cli: &Client) -> PurityDNSCheckVO {
    let mut res = PurityDNSCheckVO::default();
    let (val, ms, _) = do_json_get(cli, "http://edns.ip-api.com/json", &[]);
    res.latency_ms = ms;
    if let Some(v) = val
        && let Some(dns) = v.get("dns")
    {
        let ip = jstr(dns, "ip");
        if !ip.is_empty() {
            res.ok = true;
            res.dns_ip = ip;
            res.dns_geo = jstr(dns, "geo");
            return res;
        }
    }
    res.summary = "DNS 出口探测超时或不可达".to_owned();
    res
}

pub fn finalize_dns_leak_check(dns: &mut PurityDNSCheckVO, exit_cc: &str, exit_country: &str) {
    if !dns.ok {
        return;
    }
    let geo_low = dns.dns_geo.to_ascii_lowercase();
    let cc = exit_cc.trim().to_ascii_uppercase();
    if cc.is_empty() {
        dns.summary = format!("DNS 出口: {} ({})", dns.dns_ip, dns.dns_geo);
        return;
    }
    if cc != "CN"
        && (geo_low.starts_with("china")
            || geo_low.contains("chinanet")
            || geo_low.contains("china unicom")
            || geo_low.contains("china mobile"))
    {
        dns.leak_suspect = true;
        dns.summary = format!("疑似 DNS 回流泄漏（出口 {cc}，DNS 位于 {}）", dns.dns_geo);
        return;
    }
    if !exit_country.is_empty() && geo_low.contains(&exit_country.to_ascii_lowercase()) {
        dns.summary = format!("DNS 出口一致（{}）", dns.dns_geo);
        return;
    }
    let geo_or_ip = if dns.dns_geo.is_empty() {
        &dns.dns_ip
    } else {
        &dns.dns_geo
    };
    dns.summary = format!("DNS 出口位于 {geo_or_ip}（出口国 {cc}）");
}

#[allow(clippy::too_many_arguments)]
fn fuse_ip_profile(
    report: &mut PurityReportVO,
    sources: Vec<PuritySourceResultVO>,
    exit_v4: &str,
    exit_v6: &str,
    direct_v4: &str,
    direct_v6: &str,
    cf_colo: &str,
    cf_warp: &str,
    cf_loc: &str,
) {
    report.cloudflare_colo = cf_colo.to_owned();
    report.cloudflare_warp = cf_warp.to_owned();
    report.direct_ipv4 = direct_v4.to_owned();
    report.direct_ipv6 = direct_v6.to_owned();

    let mut cc_votes: BTreeMap<String, usize> = BTreeMap::new();
    let mut dc_votes = 0usize;
    let mut res_votes = 0usize;
    let mut mobile_votes = 0usize;

    for s in &sources {
        if !s.ok {
            continue;
        }
        if report.exit_ipv4.is_empty() && !s.ip.is_empty() && !s.ip.contains(':') {
            report.exit_ipv4 = s.ip.clone();
        }
        if report.exit_ipv6.is_empty() && !s.ip.is_empty() && s.ip.contains(':') {
            report.exit_ipv6 = s.ip.clone();
        }
        if report.country.is_empty() && !s.country.is_empty() {
            report.country = s.country.clone();
        }
        if !s.country_code.is_empty() {
            *cc_votes.entry(s.country_code.clone()).or_insert(0) += 1;
            if report.country_code.is_empty() {
                report.country_code = s.country_code.clone();
            }
        }
        if report.asn.is_empty() && !s.asn.is_empty() {
            report.asn = s.asn.clone();
        }
        if report.org.is_empty() && !s.org.is_empty() {
            report.org = s.org.clone();
        }
        report.is_proxy |= s.is_proxy;
        report.is_vpn |= s.is_vpn;
        report.is_tor |= s.is_tor;
        if s.is_datacenter {
            report.is_datacenter = true;
            dc_votes += 1;
        }
        report.is_abuser |= s.is_abuser;
        if s.is_mobile {
            report.is_mobile = true;
            mobile_votes += 1;
        }
        if s.network_type == "residential" && !s.is_datacenter {
            res_votes += 1;
        }
        if let Some(rs) = s.risk_score
            && rs > report.risk_score
        {
            report.risk_score = rs;
        }
    }
    report.sources = sources;

    if !exit_v4.is_empty() {
        report.exit_ipv4 = exit_v4.to_owned();
    }
    if !exit_v6.is_empty() {
        report.exit_ipv6 = exit_v6.to_owned();
    }
    if report.country_code.is_empty() && !cf_loc.is_empty() {
        report.country_code = cf_loc.to_owned();
    }
    report.isp = report.org.clone();

    if report.mode == "direct" {
        report.proxy_effective = false;
    } else {
        let has_exit = !report.exit_ipv4.is_empty() || !report.exit_ipv6.is_empty();
        report.proxy_effective = if !has_exit {
            false
        } else if !direct_v4.is_empty() && !report.exit_ipv4.is_empty() {
            report.exit_ipv4 != direct_v4
        } else {
            true
        };
        if report.proxy_effective
            && !report.exit_ipv6.is_empty()
            && !direct_v6.is_empty()
            && report.exit_ipv6 == direct_v6
        {
            report.ipv6_leak_suspect = true;
        }
    }

    let org_low = format!("{} {}", report.org, report.asn).to_ascii_lowercase();
    const CLOUD_HINTS: &[&str] = &[
        "amazon",
        "google cloud",
        "digitalocean",
        "vultr",
        "linode",
        "akamai",
        "hetzner",
        "ovh",
        "alibaba",
        "tencent",
        "oracle",
        "microsoft",
        "cloudflare",
        "choopa",
        "zenlayer",
        "dmit",
        "bandwagon",
        "it7",
    ];
    if CLOUD_HINTS.iter().any(|h| org_low.contains(h)) {
        report.is_datacenter = true;
    }

    if report.is_datacenter || dc_votes > 0 {
        report.network_type = "datacenter".to_owned();
        report.network_type_label = "机房托管 (Datacenter)".to_owned();
    } else if report.is_mobile || mobile_votes > 0 {
        report.network_type = "mobile".to_owned();
        report.network_type_label = "移动蜂窝 (Mobile)".to_owned();
    } else if res_votes > 0 {
        report.network_type = "residential".to_owned();
        report.network_type_label = "住宅家宽 (ISP/Residential)".to_owned();
    } else {
        report.network_type = "unknown".to_owned();
        report.network_type_label = "未知类型".to_owned();
    }

    if cc_votes.is_empty() {
        report.native_status = "unknown".to_owned();
        report.native_label = "未识别".to_owned();
    } else if cc_votes.len() > 1 {
        report.native_status = "broadcast".to_owned();
        report.native_label = "疑似广播 IP（多源国家不一致）".to_owned();
    } else {
        report.native_status = "native".to_owned();
        report.native_label = "多源定位一致（疑似原生）".to_owned();
    }
}

/// 透明可解释的 0~100 纯度评分引擎
pub fn compute_purity_score(report: &mut PurityReportVO) {
    if report.exit_ipv4.is_empty() && report.exit_ipv6.is_empty() {
        report.score = 0;
        report.grade = "D".to_owned();
        report.verdict = "无法连接出口，请检查节点或代理状态".to_owned();
        report.deductions = vec![PurityDeductionVO {
            reason: "所有 IP 情报源探测失败，代理出口不可达".to_owned(),
            points: -100,
            level: "high".to_owned(),
        }];
        return;
    }

    let mut score = 100i32;
    let mut deductions = Vec::new();
    let mut deduct = |reason: String, pts: i32, level: &str| {
        if pts > 0 {
            score -= pts;
            deductions.push(PurityDeductionVO {
                reason,
                points: -pts,
                level: level.to_owned(),
            });
        }
    };

    if report.is_tor {
        deduct("命中 Tor 出口节点名单（极高风控）".into(), 45, "high");
    }
    if report.is_datacenter {
        deduct("出口为机房托管 IP（非住宅家宽）".into(), 22, "medium");
    }
    if report.is_vpn && report.is_proxy {
        deduct("同时被标记为 VPN 与公共代理出口".into(), 18, "high");
    } else if report.is_vpn {
        deduct("被威胁情报库识别为商业 VPN 节点".into(), 12, "medium");
    } else if report.is_proxy {
        deduct("被威胁情报库识别为 Proxy 代理节点".into(), 14, "medium");
    }
    if report.is_abuser {
        deduct("存在历史滥用/攻击记录 (Abuser)".into(), 20, "high");
    }

    let max_risk = report
        .risk_score
        .max(report.abuseipdb_score.unwrap_or(0))
        .max(report.ipqs_fraud_score.unwrap_or(0));
    if max_risk >= 75 {
        deduct(format!("综合风险评分极高 ({max_risk}/100)"), 25, "high");
    } else if max_risk >= 45 {
        deduct(format!("综合风险评分偏高 ({max_risk}/100)"), 14, "medium");
    } else if max_risk >= 20 {
        deduct(format!("存在轻度风险分 ({max_risk}/100)"), 6, "low");
    }

    if report.native_status == "broadcast" {
        deduct("多情报源国家定位不一致（疑似广播 IP）".into(), 8, "low");
    }
    if report.dns_check.leak_suspect {
        deduct("检测到 DNS 回流泄漏风险".into(), 10, "medium");
    }
    if report.ipv6_leak_suspect {
        deduct("检测到 IPv6 绕过代理直连泄漏".into(), 12, "high");
    }

    let mut svc_penalty = 0i32;
    let mut blocked_names = Vec::new();
    for s in &report.services {
        if s.status == "blocked" {
            blocked_names.push(s.name.as_str());
            svc_penalty += if matches!(s.category.as_str(), "ai" | "commerce") {
                5
            } else {
                3
            };
        }
    }
    svc_penalty = svc_penalty.min(18);
    if svc_penalty > 0 {
        deduct(
            format!("部分目标平台触发地区或风控拦截 ({})", blocked_names.join(" / ")),
            svc_penalty,
            "medium",
        );
    }

    report.score = score.max(0);
    report.deductions = deductions;
    let (grade, verdict) = match report.score {
        90..=100 => ("A+", "极净住宅级出口，适合 AI / 支付等高风控场景"),
        80..=89 => ("A", "优质纯净节点，风控风险很低"),
        65..=79 => ("B", "良好可用，日常开发与 AI 使用基本稳定"),
        45..=64 => ("C", "一般机房或轻度风控节点，敏感账号慎用"),
        _ => ("D", "高风控/脏 IP 或严重拦截，不建议用于重要账号"),
    };
    report.grade = grade.to_owned();
    report.verdict = verdict.to_owned();
}

// ==================== 12 项全场景平台探测（AI / 流媒体 / 电商支付） ====================

type ProbeFn = fn(&Client) -> PurityServiceCheckVO;

const SERVICE_PROBES: &[ProbeFn] = &[
    probe_openai,
    probe_claude,
    probe_gemini,
    probe_github,
    probe_netflix,
    probe_youtube,
    probe_tiktok,
    probe_disney,
    probe_paypal,
    probe_stripe,
    probe_amazon,
    probe_reddit,
];

fn probe_http(cli: &Client, url: &str) -> Result<(u16, String, String, i64), (i64, String)> {
    let t0 = Instant::now();
    match cli.get(url).header("Accept-Language", "en-US,en;q=0.9").send() {
        Ok(resp) => {
            let ms = t0.elapsed().as_millis() as i64;
            let code = resp.status().as_u16();
            let final_url = resp.url().to_string();
            let body = resp.text().unwrap_or_default();
            let snippet = body.chars().take(16_384).collect();
            Ok((code, final_url, snippet, ms))
        }
        Err(e) => Err((t0.elapsed().as_millis() as i64, e.to_string())),
    }
}

fn new_svc(id: &str, name: &str, cat: &str) -> PurityServiceCheckVO {
    PurityServiceCheckVO {
        id: id.to_owned(),
        name: name.to_owned(),
        category: cat.to_owned(),
        ..Default::default()
    }
}

fn probe_openai(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("openai", "OpenAI / ChatGPT", "ai");
    let (code, _, body, ms) = match probe_http(cli, "https://chatgpt.com/cdn-cgi/trace") {
        Ok(v) => v,
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接超时".into();
            vo.detail = err;
            return vo;
        }
    };
    vo.latency_ms = ms;
    vo.http_code = code;
    let loc = parse_trace_kv(&body)
        .get("loc")
        .cloned()
        .unwrap_or_default()
        .to_ascii_uppercase();
    vo.region = loc.clone();
    let api_code = match probe_http(cli, "https://api.openai.com/v1/models") {
        Ok((c, _, _, ams)) => {
            if ams > 0 {
                vo.latency_ms = ams;
            }
            vo.http_code = c;
            c
        }
        Err(_) => 0,
    };
    let loc_s = if loc.is_empty() { "-" } else { &loc };
    if matches!(loc.as_str(), "CN" | "HK" | "RU" | "MO") || api_code == 403 || api_code == 451 {
        vo.status = "blocked".into();
        vo.label = "地区/风控受限".into();
        vo.detail = format!("CF 地区 {loc_s} · API HTTP {api_code}");
    } else if api_code == 401 || api_code == 200 {
        vo.status = "ok".into();
        vo.label = "可直达解锁".into();
        vo.detail = format!("地区 {loc_s} · API 握手正常 ({api_code})");
    } else {
        vo.status = "limited".into();
        vo.label = format!("状态 HTTP {api_code}");
        vo.detail = format!("地区 {loc_s} · 需留意风控");
    }
    vo
}

fn probe_claude(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("claude", "Claude (Anthropic)", "ai");
    let (code, _, body, ms) = match probe_http(cli, "https://claude.ai/cdn-cgi/trace") {
        Ok(v) => v,
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接超时".into();
            vo.detail = err;
            return vo;
        }
    };
    vo.latency_ms = ms;
    vo.http_code = code;
    let loc = parse_trace_kv(&body)
        .get("loc")
        .cloned()
        .unwrap_or_default()
        .to_ascii_uppercase();
    vo.region = loc.clone();
    let api_code = match probe_http(cli, "https://api.anthropic.com/v1/messages") {
        Ok((c, _, _, ams)) => {
            if ams > 0 {
                vo.latency_ms = ams;
            }
            vo.http_code = c;
            c
        }
        Err(_) => 0,
    };
    let loc_s = if loc.is_empty() { "-" } else { &loc };
    if matches!(loc.as_str(), "CN" | "HK" | "RU" | "MO") || api_code == 403 || api_code == 451 {
        vo.status = "blocked".into();
        vo.label = "地区/风控受限".into();
        vo.detail = format!("地区 {loc_s} · API HTTP {api_code}");
    } else if matches!(api_code, 401 | 400 | 405) {
        vo.status = "ok".into();
        vo.label = "可直达解锁".into();
        vo.detail = format!("地区 {loc_s} · API 正常响应 ({api_code})");
    } else {
        vo.status = "limited".into();
        vo.label = format!("状态 HTTP {api_code}");
        vo.detail = format!("地区 {loc_s}");
    }
    vo
}

fn probe_gemini(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("gemini", "Google Gemini", "ai");
    match probe_http(cli, "https://gemini.google.com/") {
        Ok((code, final_url, body, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            let low = format!("{final_url} {body}").to_ascii_lowercase();
            if code == 403 || code == 451 || (low.contains("faq") && low.contains("not available")) {
                vo.status = "blocked".into();
                vo.label = "地区不支持".into();
                vo.detail = format!("HTTP {code}");
            } else if (200..400).contains(&code) {
                vo.status = "ok".into();
                vo.label = "可正常访问".into();
                vo.detail = format!("HTTP {code}");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = final_url;
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接超时".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_github(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("github", "GitHub / Copilot", "ai");
    match probe_http(cli, "https://api.github.com/zen") {
        Ok((code, _, _, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if code == 200 {
                vo.status = "ok".into();
                vo.label = "稳定直达".into();
                vo.detail = "API 正常 (200)".into();
            } else if code == 403 || code == 429 {
                vo.status = "limited".into();
                vo.label = "速率受限".into();
                vo.detail = format!("共享出口限流 ({code})");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "状态异常".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_netflix(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("netflix", "Netflix", "streaming");
    let (c1, _, _, ms1) = match probe_http(cli, "https://www.netflix.com/title/81280792") {
        Ok(v) => v,
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
            return vo;
        }
    };
    vo.latency_ms = ms1;
    vo.http_code = c1;
    if c1 == 200 {
        vo.status = "ok".into();
        vo.label = "完整解锁".into();
        vo.detail = "支持非自制版权剧 (200)".into();
    } else if c1 == 403 {
        vo.status = "blocked".into();
        vo.label = "代理/地区拦截".into();
        vo.detail = "触发代理封禁 (403)".into();
    } else if let Ok((c2, _, _, ms2)) = probe_http(cli, "https://www.netflix.com/title/80018499") {
        if ms2 > 0 {
            vo.latency_ms = ms2;
        }
        if c2 == 200 {
            vo.status = "limited".into();
            vo.label = "仅解锁自制剧".into();
            vo.detail = "非自制剧 404 / 自制剧 200".into();
        } else {
            vo.status = "blocked".into();
            vo.label = "不可用".into();
            vo.detail = format!("HTTP {c1} / {c2}");
        }
    } else {
        vo.status = "blocked".into();
        vo.label = "不可用".into();
        vo.detail = format!("HTTP {c1}");
    }
    vo
}

fn probe_youtube(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("youtube", "YouTube", "streaming");
    match probe_http(cli, "https://www.youtube.com/premium") {
        Ok((code, _, body, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if let Some(caps) = re_youtube_country().captures(&body) {
                vo.region = caps[1].to_owned();
            }
            let reg = if vo.region.is_empty() { "-" } else { &vo.region };
            if code == 200 {
                if body.to_ascii_lowercase().contains("youtube premium is not available") {
                    vo.status = "limited".into();
                    vo.label = "仅常规访问".into();
                    vo.detail = format!("地区 {reg} 不支持 Premium");
                } else {
                    vo.status = "ok".into();
                    vo.label = "完整可用".into();
                    vo.detail = format!("送中检测正常 · 地区 {reg}");
                }
            } else {
                vo.status = "blocked".into();
                vo.label = format!("受限 ({code})");
                vo.detail = "访问异常".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_tiktok(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("tiktok", "TikTok", "streaming");
    match probe_http(cli, "https://www.tiktok.com/") {
        Ok((code, _, _, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if matches!(code, 200 | 301 | 302) {
                vo.status = "ok".into();
                vo.label = "可正常访问".into();
                vo.detail = format!("HTTP {code}");
            } else if code == 403 || code == 451 {
                vo.status = "blocked".into();
                vo.label = "地区/风控封锁".into();
                vo.detail = format!("HTTP {code}");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "状态异常".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_disney(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("disney", "Disney+", "streaming");
    match probe_http(cli, "https://www.disneyplus.com/") {
        Ok((code, final_url, _, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if code == 403 || final_url.to_ascii_lowercase().contains("unavailable") {
                vo.status = "blocked".into();
                vo.label = "地区不可用".into();
                vo.detail = format!("HTTP {code}");
            } else if (200..400).contains(&code) {
                vo.status = "ok".into();
                vo.label = "可访问".into();
                vo.detail = format!("HTTP {code}");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "可能受限".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_paypal(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("paypal", "PayPal 支付", "commerce");
    match probe_http(cli, "https://www.paypal.com/signin") {
        Ok((code, _, body, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if code == 403 || code == 429 || body.to_ascii_lowercase().contains("access denied") {
                vo.status = "blocked".into();
                vo.label = "WAF 拦截".into();
                vo.detail = format!("触发风控拦截 ({code})");
            } else if (200..400).contains(&code) {
                vo.status = "ok".into();
                vo.label = "直达正常".into();
                vo.detail = format!("登录页可达 ({code})");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "需注意风控".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_stripe(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("stripe", "Stripe 支付", "commerce");
    match probe_http(cli, "https://api.stripe.com/v1") {
        Ok((code, _, _, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if code == 401 || code == 200 {
                vo.status = "ok".into();
                vo.label = "接口畅通".into();
                vo.detail = format!("API 正常响应 ({code})");
            } else if code == 403 || code == 429 {
                vo.status = "blocked".into();
                vo.label = "风控拦截".into();
                vo.detail = format!("HTTP {code}");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "状态异常".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_amazon(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("amazon", "Amazon 电商", "commerce");
    match probe_http(cli, "https://www.amazon.com/") {
        Ok((code, _, body, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            let low = body.to_ascii_lowercase();
            if code == 503 || low.contains("validatecaptcha") || low.contains("robot check") {
                vo.status = "limited".into();
                vo.label = "触发人机校验".into();
                vo.detail = format!("机房/高频出口特征 ({code})");
            } else if code == 403 {
                vo.status = "blocked".into();
                vo.label = "访问拒绝".into();
                vo.detail = "HTTP 403".into();
            } else if (200..400).contains(&code) {
                vo.status = "ok".into();
                vo.label = "正常直达".into();
                vo.detail = format!("HTTP {code}");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "状态异常".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}

fn probe_reddit(cli: &Client) -> PurityServiceCheckVO {
    let mut vo = new_svc("reddit", "Reddit (风控风向标)", "commerce");
    match probe_http(cli, "https://www.reddit.com/") {
        Ok((code, _, _, ms)) => {
            vo.latency_ms = ms;
            vo.http_code = code;
            if code == 403 || code == 429 {
                vo.status = "blocked".into();
                vo.label = "IP 被拉黑".into();
                vo.detail = format!("脏机房 IP 常见拦截 ({code})");
            } else if (200..400).contains(&code) {
                vo.status = "ok".into();
                vo.label = "未被拦截".into();
                vo.detail = format!("HTTP {code}");
            } else {
                vo.status = "limited".into();
                vo.label = format!("HTTP {code}");
                vo.detail = "可能受限".into();
            }
        }
        Err((ms, err)) => {
            vo.latency_ms = ms;
            vo.status = "error".into();
            vo.label = "连接失败".into();
            vo.detail = err;
        }
    }
    vo
}
