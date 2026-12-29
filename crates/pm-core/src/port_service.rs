use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::config::{
    AppError, AppResult, CODE_ACCESS_DENIED, FORCE_RETRY_WAIT_MS, FORCE_WAIT_MS, GRACEFUL_WAIT_MS,
    PROTOCOL_ALL, PROTOCOL_TCP, PROTOCOL_UDP, is_protected_pid_const, is_protected_process_name,
};
use crate::model::{
    CloseTcpConnectionRequest, FileLockInspectVO, FileLockProcessVO, KillResultVO,
    KilledProcessItemVO, PortBindingVO, PortDetailVO, PortListResponseVO, PortProbeResultVO,
    ProcessInfoVO, SetProcessEfficiencyRequest, SetProcessPriorityRequest, SystemTelemetryVO,
    UnlockFileRequest,
};
use crate::win_filelock::find_locking_processes;
use crate::win_net::{close_tcp_v4_connection, list_all_inet_sockets, list_ipv4_inet_sockets};
use crate::win_process::{
    BasicProcEntry, collect_ancestor_pids, collect_descendants_ordered, inspect_process,
    inspect_process_opt, process_exists, set_process_efficiency_mode, set_process_priority,
    signal_terminate_process, snapshot_processes, wait_pids_exit,
};
use crate::win_telemetry::get_system_telemetry_snapshot;

const SNAPSHOT_CACHE_TTL: Duration = Duration::from_millis(280);

struct SnapCache {
    cached_at_v4: Option<Instant>,
    cached_v4: Vec<PortBindingVO>,
    cached_at_all: Option<Instant>,
    cached_all: Vec<PortBindingVO>,
    cached_at_proc: Option<Instant>,
    cached_proc: HashMap<u32, BasicProcEntry>,
}

impl Default for SnapCache {
    fn default() -> Self {
        Self {
            cached_at_v4: None,
            cached_v4: Vec::new(),
            cached_at_all: None,
            cached_all: Vec::new(),
            cached_at_proc: None,
            cached_proc: HashMap::new(),
        }
    }
}

/// 端口占用检索、进程树生命周期安全控制与文件占用解锁核心领域服务
pub struct PortService {
    kill_mu: Mutex<()>,
    snap_mu: Mutex<SnapCache>,
    self_pid: u32,
    ancestor_pids: HashSet<u32>,
}

impl Default for PortService {
    fn default() -> Self {
        Self::new()
    }
}

impl PortService {
    pub fn new() -> Self {
        let self_pid = std::process::id();
        Self {
            kill_mu: Mutex::new(()),
            snap_mu: Mutex::new(SnapCache::default()),
            self_pid,
            ancestor_pids: collect_ancestor_pids(self_pid),
        }
    }

    pub fn self_pid(&self) -> u32 {
        self.self_pid
    }

    /// 主动失效短窗口快照缓存（终止或启动进程后立即生效）
    pub fn invalidate_cache(&self) {
        let mut cache = self.snap_mu.lock().unwrap_or_else(|e| e.into_inner());
        cache.cached_at_v4 = None;
        cache.cached_at_all = None;
        cache.cached_at_proc = None;
    }

    /// 获取带 280ms 缓存的进程树快照
    pub fn snapshot_processes_cached(&self) -> HashMap<u32, BasicProcEntry> {
        {
            let cache = self.snap_mu.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = cache.cached_at_proc
                && at.elapsed() <= SNAPSHOT_CACHE_TTL
            {
                return cache.cached_proc.clone();
            }
        }
        let fresh = snapshot_processes().unwrap_or_default();
        let mut cache = self.snap_mu.lock().unwrap_or_else(|e| e.into_inner());
        cache.cached_proc = fresh.clone();
        cache.cached_at_proc = Some(Instant::now());
        fresh
    }

    /// 四重防误杀红线校验（无 PID 内核态 / PID 0&4 / 自身与祖先进程链 / 21 个核心系统进程）
    pub fn get_protection_status(&self, pid: Option<u32>, process_name: &str) -> (bool, String) {
        let Some(p) = pid else {
            return (
                true,
                "连接未关联具体用户态进程 PID（可能属于内核协议栈如 TIME_WAIT 套接字）".to_owned(),
            );
        };
        if is_protected_pid_const(p) {
            return (true, "Windows 内核系统进程".to_owned());
        }
        if p == self.self_pid {
            return (true, "当前端口管理软件自身进程".to_owned());
        }
        if self.ancestor_pids.contains(&p) {
            return (true, "当前端口管理软件的宿主/父进程链".to_owned());
        }
        if is_protected_process_name(process_name) {
            return (
                true,
                format!("Windows 核心系统关键服务 ({})", process_name.trim()),
            );
        }
        (false, String::new())
    }

    fn read_process_vo(
        &self,
        pid: Option<u32>,
        proc_snap: &HashMap<u32, BasicProcEntry>,
        cache: &mut HashMap<u32, Option<ProcessInfoVO>>,
    ) -> Option<ProcessInfoVO> {
        let p = pid?;
        if let Some(hit) = cache.get(&p) {
            return hit.clone();
        }
        let skip_cmd = proc_snap
            .get(&p)
            .is_some_and(|b| self.get_protection_status(Some(p), &b.name).0);
        let Some(meta) = inspect_process_opt(p, proc_snap, skip_cmd) else {
            cache.insert(p, None);
            return None;
        };
        let (is_protected, protect_reason) = self.get_protection_status(Some(p), &meta.name);
        let vo = ProcessInfoVO {
            pid: meta.pid,
            ppid: meta.ppid,
            name: meta.name,
            exe: meta.exe,
            cmdline: meta.cmdline,
            username: meta.username,
            status: meta.status,
            memory_mb: meta.memory_mb,
            cpu_percent: meta.cpu_percent,
            priority: meta.priority,
            efficiency_mode: meta.efficiency_mode,
            create_time: meta.create_time,
            create_time_ns: meta.create_time_ns,
            is_protected,
            protect_reason,
        };
        cache.insert(p, Some(vo.clone()));
        Some(vo)
    }

    fn scan_bindings(&self, include_ipv6: bool) -> AppResult<Vec<PortBindingVO>> {
        {
            let cache = self.snap_mu.lock().unwrap_or_else(|e| e.into_inner());
            if include_ipv6 {
                if let Some(at) = cache.cached_at_all
                    && at.elapsed() <= SNAPSHOT_CACHE_TTL
                {
                    return Ok(cache.cached_all.clone());
                }
            } else if let Some(at) = cache.cached_at_v4
                && at.elapsed() <= SNAPSHOT_CACHE_TTL
            {
                return Ok(cache.cached_v4.clone());
            }
        }

        let raw_sockets = if include_ipv6 {
            list_all_inet_sockets()?
        } else {
            list_ipv4_inet_sockets()?
        };
        let proc_snap = self.snapshot_processes_cached();
        let mut proc_cache: HashMap<u32, Option<ProcessInfoVO>> = HashMap::with_capacity(128);
        let mut bindings = Vec::with_capacity(raw_sockets.len());

        for rs in raw_sockets {
            let process = self.read_process_vo(rs.pid, &proc_snap, &mut proc_cache);
            bindings.push(PortBindingVO {
                protocol: rs.protocol.to_owned(),
                ip_version: rs.ip_version.to_owned(),
                local_ip: rs.local_ip,
                local_port: rs.local_port,
                remote_ip: rs.remote_ip,
                remote_port: rs.remote_port,
                status: rs.status.to_owned(),
                is_listening: rs.is_listening,
                pid: rs.pid,
                process,
            });
        }

        // 默认稳定排序：监听态优先 -> 端口升序 -> TCP 优先 -> PID 升序
        bindings.sort_by(|a, b| {
            b.is_listening
                .cmp(&a.is_listening)
                .then_with(|| a.local_port.cmp(&b.local_port))
                .then_with(|| (b.protocol == PROTOCOL_TCP).cmp(&(a.protocol == PROTOCOL_TCP)))
                .then_with(|| a.pid.unwrap_or(0).cmp(&b.pid.unwrap_or(0)))
        });

        let mut cache = self.snap_mu.lock().unwrap_or_else(|e| e.into_inner());
        if include_ipv6 {
            cache.cached_all = bindings.clone();
            cache.cached_at_all = Some(Instant::now());
        } else {
            cache.cached_v4 = bindings.clone();
            cache.cached_at_v4 = Some(Instant::now());
        }
        Ok(bindings)
    }

    pub fn list_runtime_bindings_include_ipv6(
        &self,
        listen_only: bool,
    ) -> AppResult<Vec<PortBindingVO>> {
        let items = self.scan_bindings(true)?;
        if !listen_only {
            return Ok(items);
        }
        Ok(items.into_iter().filter(|b| b.is_listening).collect())
    }

    fn is_protected_binding(&self, item: &PortBindingVO) -> bool {
        let Some(pid) = item.pid else {
            return true;
        };
        if let Some(proc_vo) = &item.process {
            return proc_vo.is_protected;
        }
        self.get_protection_status(Some(pid), "").0
    }

    /// 多维检索 IPv4 用户态可管理端口列表
    pub fn list_port_bindings(
        &self,
        port: Option<u16>,
        keyword: &str,
        protocol: &str,
        status: &str,
        listen_only: bool,
    ) -> AppResult<PortListResponseVO> {
        let started = Instant::now();
        let all_items = self.scan_bindings(false)?;
        let norm_proto = {
            let s = protocol.trim().to_ascii_uppercase();
            if s.is_empty() {
                PROTOCOL_ALL.to_owned()
            } else {
                s
            }
        };
        let norm_status = status.trim().to_ascii_uppercase();
        let norm_kw = keyword.trim().to_ascii_lowercase();

        let mut filtered = Vec::with_capacity(all_items.len());
        let mut unique_ports = HashSet::new();
        let mut unique_pids = HashSet::new();
        let mut listening_count = 0usize;

        for item in all_items {
            if self.is_protected_binding(&item) {
                continue;
            }
            if listen_only && !item.is_listening {
                continue;
            }
            if let Some(p) = port
                && item.local_port != p
            {
                continue;
            }
            if (norm_proto == PROTOCOL_TCP || norm_proto == PROTOCOL_UDP)
                && item.protocol != norm_proto
            {
                continue;
            }
            if !norm_status.is_empty()
                && norm_status != "ALL"
                && item.status.to_ascii_uppercase() != norm_status
            {
                continue;
            }
            if !norm_kw.is_empty() && !matches_keyword(&item, &norm_kw) {
                continue;
            }

            if item.is_listening {
                listening_count += 1;
            }
            unique_ports.insert(item.local_port);
            if let Some(pid) = item.pid {
                unique_pids.insert(pid);
            }
            filtered.push(item);
        }

        let elapsed_ms = ((started.elapsed().as_micros() as f64) / 100.0).round() / 10.0;
        Ok(PortListResponseVO {
            total: filtered.len(),
            listening_count,
            unique_ports: unique_ports.len(),
            unique_pids: unique_pids.len(),
            self_pid: self.self_pid,
            elapsed_ms,
            telemetry: Some(self.get_system_telemetry()),
            items: filtered,
        })
    }

    pub fn get_port_detail(&self, port: u16) -> AppResult<PortDetailVO> {
        let all_items = self.scan_bindings(false)?;
        let mut matched = Vec::new();
        let mut processes = Vec::new();
        let mut seen_pids = HashSet::new();
        let mut has_listener = false;

        for item in all_items {
            if item.local_port != port {
                continue;
            }
            if item.is_listening {
                has_listener = true;
            }
            if let (Some(pid), Some(proc_vo)) = (item.pid, &item.process)
                && seen_pids.insert(pid)
            {
                processes.push(proc_vo.clone());
            }
            matched.push(item);
        }

        Ok(PortDetailVO {
            port,
            is_occupied: !matched.is_empty(),
            has_listener,
            bindings: matched,
            processes,
        })
    }

    /// 本地端口毫秒级 TCP 握手与轻量 HTTP 状态探测
    pub fn probe_local_port(&self, port: u16) -> AppResult<PortProbeResultVO> {
        if port == 0 {
            return Err(AppError::validation("端口号必须在 1 到 65535 之间"));
        }
        let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
        let t0 = Instant::now();
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(800)) else {
            return Ok(PortProbeResultVO {
                port,
                host: "127.0.0.1".to_owned(),
                tcp_reachable: false,
                tcp_latency_ms: 0.0,
                http_status: 0,
                http_server: String::new(),
                summary: format!("TCP 127.0.0.1:{port} 连接未就绪或拒绝访问"),
            });
        };
        let latency_ms = ((t0.elapsed().as_micros() as f64) / 100.0).round() / 10.0;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(900)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(600)));

        let mut res = PortProbeResultVO {
            port,
            host: "127.0.0.1".to_owned(),
            tcp_reachable: true,
            tcp_latency_ms: latency_ms,
            http_status: 0,
            http_server: String::new(),
            summary: format!("TCP 握手成功 (耗时 {latency_ms:.1} ms)"),
        };

        let req = format!(
            "HEAD / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: PortManager-Probe/3.0\r\nConnection: close\r\n\r\n"
        );
        if stream.write_all(req.as_bytes()).is_ok() {
            let mut buf = [0u8; 2048];
            if let Ok(n) = stream.read(&mut buf)
                && n > 0
            {
                let head = String::from_utf8_lossy(&buf[..n]);
                if let Some(first_line) = head.lines().next()
                    && first_line.starts_with("HTTP/")
                    && let Some(code) = first_line
                        .split_whitespace()
                        .nth(1)
                        .and_then(|s| s.parse::<u16>().ok())
                {
                    res.http_status = code;
                    for line in head.lines().skip(1) {
                        if let Some((k, v)) = line.split_once(':')
                            && k.trim().eq_ignore_ascii_case("server")
                        {
                            res.http_server = v.trim().to_owned();
                            break;
                        }
                    }
                    res.summary = if res.http_server.is_empty() {
                        format!("TCP 连通 ({latency_ms:.1} ms) · HTTP {code}")
                    } else {
                        format!("TCP 连通 ({latency_ms:.1} ms) · HTTP {code} ({})", res.http_server)
                    };
                }
            }
        }
        Ok(res)
    }

    fn verify_pid_killable(
        &self,
        pid: u32,
        snap: &HashMap<u32, BasicProcEntry>,
    ) -> AppResult<String> {
        let mut name = snap.get(&pid).map(|b| b.name.clone()).unwrap_or_default();
        if name.is_empty()
            && let Some(meta) = inspect_process(pid, snap)
        {
            name = meta.name;
        }
        let (is_prot, reason) = self.get_protection_status(Some(pid), &name);
        if is_prot {
            return Err(AppError::protected_process(pid, &reason));
        }
        if name.is_empty() {
            name = "Unknown".to_owned();
        }
        Ok(name)
    }

    fn execute_kill_pids(
        &self,
        root_pids: &[u32],
        force: bool,
        kill_tree: bool,
        target_ports: Vec<u16>,
    ) -> AppResult<KillResultVO> {
        let proc_snap = snapshot_processes().unwrap_or_default();
        let mut ordered_targets: Vec<(u32, String, &'static str)> = Vec::new();
        let mut seen = HashSet::new();
        let mut already_exited = Vec::new();

        // 第一阶段：全量预检主进程及递归子孙进程是否触碰四重防误杀红线
        for &root_pid in root_pids {
            let (is_prot, reason) = self.get_protection_status(Some(root_pid), "");
            if is_prot {
                return Err(AppError::protected_process(root_pid, &reason));
            }
            if !process_exists(root_pid) {
                already_exited.push(KilledProcessItemVO {
                    pid: root_pid,
                    name: "Exited".to_owned(),
                    role: "target".to_owned(),
                    outcome: "already_exited".to_owned(),
                });
                continue;
            }
            let root_name = self.verify_pid_killable(root_pid, &proc_snap)?;
            if kill_tree {
                for desc in collect_descendants_ordered(root_pid, &proc_snap) {
                    if seen.contains(&desc.pid) || !process_exists(desc.pid) {
                        continue;
                    }
                    let cname = self.verify_pid_killable(desc.pid, &proc_snap)?;
                    seen.insert(desc.pid);
                    ordered_targets.push((desc.pid, cname, "child"));
                }
            }
            if seen.insert(root_pid) {
                ordered_targets.push((root_pid, root_name, "target"));
            }
        }

        if ordered_targets.is_empty() {
            if !already_exited.is_empty() {
                return Ok(KillResultVO {
                    target_ports,
                    root_pids: root_pids.to_vec(),
                    force,
                    kill_tree,
                    killed_count: already_exited.len(),
                    details: already_exited,
                });
            }
            return Err(AppError::process_not_found(root_pids[0]));
        }

        // 第二阶段：子孙优先 -> 根父进程在后发送终止动作
        let mut exited_during_signal = HashSet::new();
        let mut wait_list = Vec::with_capacity(ordered_targets.len());
        for &(pid, _, _) in &ordered_targets {
            let (exited, denied, err) = signal_terminate_process(pid, force);
            if denied {
                return Err(AppError::access_denied(pid));
            }
            if exited || (err.is_some() && !process_exists(pid)) {
                exited_during_signal.insert(pid);
                continue;
            }
            wait_list.push(pid);
        }

        let wait_ms = if force { FORCE_WAIT_MS } else { GRACEFUL_WAIT_MS };
        let (mut gone, mut alive) = wait_pids_exit(&wait_list, Duration::from_millis(wait_ms));

        if !alive.is_empty() && force {
            for &pid in &alive {
                let (_, denied, _) = signal_terminate_process(pid, true);
                if denied {
                    return Err(AppError::access_denied(pid));
                }
            }
            let (retry_gone, retry_alive) =
                wait_pids_exit(&alive, Duration::from_millis(FORCE_RETRY_WAIT_MS));
            gone.extend(retry_gone);
            alive = retry_alive;
        }

        if !alive.is_empty() {
            return Err(AppError::kill_timeout(&alive, force));
        }

        let mut details = Vec::with_capacity(already_exited.len() + ordered_targets.len());
        details.extend(already_exited);
        for (pid, name, role) in ordered_targets {
            let outcome = if !exited_during_signal.contains(&pid) && gone.get(&pid).copied().unwrap_or(false)
            {
                "terminated"
            } else {
                "already_exited"
            };
            details.push(KilledProcessItemVO {
                pid,
                name,
                role: role.to_owned(),
                outcome: outcome.to_owned(),
            });
        }

        Ok(KillResultVO {
            target_ports,
            root_pids: root_pids.to_vec(),
            force,
            kill_tree,
            killed_count: details.len(),
            details,
        })
    }

    pub fn kill_by_pid(&self, pid: u32, force: bool, kill_tree: bool) -> AppResult<KillResultVO> {
        let _guard = self.kill_mu.lock().unwrap_or_else(|e| e.into_inner());
        let res = (|| {
            let (is_prot, reason) = self.get_protection_status(Some(pid), "");
            if is_prot {
                return Err(AppError::protected_process(pid, &reason));
            }
            if !process_exists(pid) {
                return Err(AppError::process_not_found(pid));
            }
            self.execute_kill_pids(&[pid], force, kill_tree, Vec::new())
        })();
        self.invalidate_cache();
        res
    }

    pub fn kill_by_port(
        &self,
        port: u16,
        protocol: &str,
        listen_only: bool,
        force: bool,
        kill_tree: bool,
    ) -> AppResult<KillResultVO> {
        let _guard = self.kill_mu.lock().unwrap_or_else(|e| e.into_inner());
        let norm_proto = {
            let s = protocol.trim().to_ascii_uppercase();
            if s.is_empty() {
                PROTOCOL_ALL.to_owned()
            } else {
                s
            }
        };
        let res = (|| {
            let all = self.scan_bindings(false)?;
            let port_bindings: Vec<PortBindingVO> = all
                .into_iter()
                .filter(|b| b.local_port == port && (norm_proto == PROTOCOL_ALL || b.protocol == norm_proto))
                .collect();
            if port_bindings.is_empty() {
                let lbl = if norm_proto == PROTOCOL_ALL {
                    String::new()
                } else {
                    format!("协议 {norm_proto} 下")
                };
                return Err(AppError::port_not_occupied(port, format!("{lbl}无任何活动连接")));
            }

            let candidates: Vec<&PortBindingVO> = if listen_only {
                port_bindings.iter().filter(|b| b.is_listening).collect()
            } else {
                port_bindings.iter().collect()
            };
            if candidates.is_empty() {
                return Err(AppError::port_not_occupied(
                    port,
                    format!(
                        "未检测到监听态服务端进程，但存在 {} 条非监听连接；如需清理外连客户端请关闭“仅清理监听态”选项",
                        port_bindings.len()
                    ),
                ));
            }

            let mut target_pids = Vec::new();
            let mut seen = HashSet::new();
            for b in candidates {
                if let Some(pid) = b.pid
                    && seen.insert(pid)
                {
                    target_pids.push(pid);
                }
            }
            if target_pids.is_empty() {
                return Err(AppError::port_not_occupied(
                    port,
                    "连接处于系统内核回收阶段（如 TIME_WAIT），无用户态进程可终止",
                ));
            }

            self.execute_kill_pids(&target_pids, force, kill_tree, vec![port])
        })();
        self.invalidate_cache();
        res
    }

    pub fn batch_kill_pids(
        &self,
        pids: &[u32],
        force: bool,
        kill_tree: bool,
    ) -> AppResult<KillResultVO> {
        let _guard = self.kill_mu.lock().unwrap_or_else(|e| e.into_inner());
        let res = (|| {
            let mut dedup = Vec::new();
            let mut seen = HashSet::new();
            for &p in pids {
                if p == 0 {
                    let (is_prot, reason) = self.get_protection_status(Some(p), "");
                    if is_prot {
                        return Err(AppError::protected_process(p, &reason));
                    }
                    continue;
                }
                if seen.insert(p) {
                    dedup.push(p);
                }
            }
            if dedup.is_empty() {
                return Err(AppError::validation("请至少选择一个有效的目标进程 PID"));
            }
            self.execute_kill_pids(&dedup, force, kill_tree, Vec::new())
        })();
        self.invalidate_cache();
        res
    }

    pub fn get_system_telemetry(&self) -> SystemTelemetryVO {
        get_system_telemetry_snapshot()
    }

    pub fn close_tcp_connection(&self, req: &CloseTcpConnectionRequest) -> AppResult<()> {
        if req.local_port == 0 || req.remote_port == 0 {
            return Err(AppError::validation(
                "仅支持断开已建立连接的 TCP 会话（本地与远端端口均须在 1~65535 之间）",
            ));
        }
        if req.pid > 0 {
            let snap = self.snapshot_processes_cached();
            let pname = snap.get(&req.pid).map(|b| b.name.as_str()).unwrap_or("");
            let (is_prot, reason) = self.get_protection_status(Some(req.pid), pname);
            if is_prot {
                return Err(AppError::protected_process(req.pid, &reason));
            }
        }
        close_tcp_v4_connection(&req.local_ip, req.local_port, &req.remote_ip, req.remote_port)
            .map_err(|(denied, msg)| {
                if denied {
                    AppError::new(
                        CODE_ACCESS_DENIED,
                        "权限不足：断开内核 TCP 连接需以管理员身份运行软件。",
                    )
                } else {
                    AppError::validation(msg)
                }
            })?;
        self.invalidate_cache();
        Ok(())
    }

    pub fn update_process_priority(&self, req: &SetProcessPriorityRequest) -> AppResult<()> {
        if req.pid == 0 {
            return Err(AppError::validation("PID 必须为正整数"));
        }
        let snap = self.snapshot_processes_cached();
        let pname = snap.get(&req.pid).map(|b| b.name.as_str()).unwrap_or("");
        let (is_prot, reason) = self.get_protection_status(Some(req.pid), pname);
        if is_prot {
            return Err(AppError::protected_process(req.pid, &reason));
        }
        set_process_priority(req.pid, req.create_time_ns, &req.priority).map_err(|(denied, msg)| {
            if denied {
                AppError::access_denied(req.pid)
            } else {
                AppError::validation(msg)
            }
        })?;
        self.invalidate_cache();
        Ok(())
    }

    pub fn update_process_efficiency_mode(
        &self,
        req: &SetProcessEfficiencyRequest,
    ) -> AppResult<()> {
        if req.pid == 0 {
            return Err(AppError::validation("PID 必须为正整数"));
        }
        let snap = self.snapshot_processes_cached();
        let pname = snap.get(&req.pid).map(|b| b.name.as_str()).unwrap_or("");
        let (is_prot, reason) = self.get_protection_status(Some(req.pid), pname);
        if is_prot {
            return Err(AppError::protected_process(req.pid, &reason));
        }
        set_process_efficiency_mode(req.pid, req.create_time_ns, req.enable).map_err(
            |(denied, msg)| {
                if denied {
                    AppError::access_denied(req.pid)
                } else {
                    AppError::validation(msg)
                }
            },
        )?;
        self.invalidate_cache();
        Ok(())
    }

    pub fn inspect_file_locks(&self, target_path: &str) -> AppResult<FileLockInspectVO> {
        let proc_snap = self.snapshot_processes_cached();
        let (clean_path, is_dir, scanned_files, hits) =
            find_locking_processes(target_path, &proc_snap)?;
        let mut processes = Vec::with_capacity(hits.len());
        let mut killable_count = 0usize;

        for h in hits {
            let meta = inspect_process_opt(h.pid, &proc_snap, false);
            let mut name = h.app_name.clone();
            let mut exe = String::new();
            let mut cmdline = String::new();
            let mut memory_mb = None;
            let mut cpu_percent = None;
            let mut create_time_ns = 0i64;
            if let Some(m) = meta {
                if !m.name.is_empty() {
                    name = m.name;
                }
                exe = m.exe;
                cmdline = m.cmdline;
                memory_mb = m.memory_mb;
                cpu_percent = m.cpu_percent;
                create_time_ns = m.create_time_ns;
            }
            if name.is_empty() {
                name = proc_snap
                    .get(&h.pid)
                    .map(|b| b.name.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Unknown".to_owned());
            }
            let (is_protected, protect_reason) = self.get_protection_status(Some(h.pid), &name);
            if !is_protected {
                killable_count += 1;
            }
            processes.push(FileLockProcessVO {
                pid: h.pid,
                name,
                exe,
                cmdline,
                app_type: h.app_type,
                service_name: h.service_name,
                lock_reason: h.lock_reason,
                memory_mb,
                cpu_percent,
                create_time_ns,
                is_protected,
                protect_reason,
            });
        }

        Ok(FileLockInspectVO {
            target_path: clean_path,
            is_dir,
            scanned_files,
            locked_count: processes.len(),
            killable_count,
            processes,
        })
    }

    pub fn unlock_file_locks(&self, req: &UnlockFileRequest) -> AppResult<KillResultVO> {
        let mut target_pids = req.pids.clone();
        if target_pids.is_empty() {
            if req.target_path.trim().is_empty() {
                return Err(AppError::validation(
                    "请提供被占用的文件路径或待清理的进程 PID 列表",
                ));
            }
            let inspected = self.inspect_file_locks(&req.target_path)?;
            for p in &inspected.processes {
                if !p.is_protected {
                    target_pids.push(p.pid);
                }
            }
            if target_pids.is_empty() {
                if inspected.locked_count > 0 {
                    return Err(AppError::validation(
                        "占用该资源的均为系统受保护进程，已安全拦截终止操作",
                    ));
                }
                return Ok(KillResultVO {
                    target_ports: Vec::new(),
                    root_pids: Vec::new(),
                    force: req.force,
                    kill_tree: req.kill_tree,
                    killed_count: 0,
                    details: Vec::new(),
                });
            }
        }
        self.batch_kill_pids(&target_pids, req.force, req.kill_tree)
    }
}

fn matches_keyword(item: &PortBindingVO, kw: &str) -> bool {
    if item.local_port.to_string().contains(kw) {
        return true;
    }
    if let Some(pid) = item.pid
        && pid.to_string().contains(kw)
    {
        return true;
    }
    if item.local_ip.to_ascii_lowercase().contains(kw) {
        return true;
    }
    if let Some(proc_vo) = &item.process
        && (proc_vo.name.to_ascii_lowercase().contains(kw)
            || proc_vo.cmdline.to_ascii_lowercase().contains(kw)
            || proc_vo.exe.to_ascii_lowercase().contains(kw))
    {
        return true;
    }
    false
}
