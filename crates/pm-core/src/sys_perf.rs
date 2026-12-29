//! 高精度性能监控采集器（对标 Velt Performance）：
//! - 全逻辑处理器每核 CPU 占用（`NtQuerySystemInformation(SystemProcessorPerformanceInformation)`）
//! - 内存组成明细（`GetPerformanceInfo`）
//! - 物理磁盘读写吞吐与活跃度（动态加载 `pdh.dll` 英文计数器）
//! - 网卡上下行吞吐与活跃适配器列表（`GetIfTable2` + `GetBestInterfaceEx`）

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetBestInterfaceEx, GetIfTable2, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL,
    MIB_IF_ROW2,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKADDR_INET};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows_core::{PCWSTR, s, w};

use crate::model::{NetAdapterVO, PerformanceSnapshotVO};
use crate::win_encoding::decode_utf16_nul;

const HISTORY_LEN: usize = 60;
const SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION: u32 = 8;

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(
        information_class: u32,
        information: *mut c_void,
        information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SysProcPerfInfo {
    idle_time: i64,
    kernel_time: i64,
    user_time: i64,
    dpc_time: i64,
    interrupt_time: i64,
    interrupt_count: u32,
}

#[repr(C)]
#[derive(Default)]
struct PdhFmtCounterValue {
    status: u32,
    double_value: f64,
}

type PdhOpenQueryWFn = unsafe extern "system" fn(PCWSTR, usize, *mut *mut c_void) -> u32;
type PdhAddEnglishCounterWFn =
    unsafe extern "system" fn(*mut c_void, PCWSTR, usize, *mut *mut c_void) -> u32;
type PdhCollectQueryDataFn = unsafe extern "system" fn(*mut c_void) -> u32;
type PdhGetFormattedCounterValueFn =
    unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut PdhFmtCounterValue) -> u32;

struct PdhDiskState {
    _lib: HMODULE,
    query: *mut c_void,
    idle_counter: *mut c_void,
    read_counter: *mut c_void,
    write_counter: *mut c_void,
    collect_fn: PdhCollectQueryDataFn,
    get_val_fn: PdhGetFormattedCounterValueFn,
    primed: bool,
}

// SAFETY: PdhDiskState is only accessed behind the global PerfState Mutex.
unsafe impl Send for PdhDiskState {}

impl PdhDiskState {
    fn try_init() -> Option<Self> {
        // SAFETY: dynamically resolving standard Windows PDH API from pdh.dll.
        unsafe {
            let lib = LoadLibraryW(w!("pdh.dll")).ok()?;
            let open_fn: PdhOpenQueryWFn =
                std::mem::transmute(GetProcAddress(lib, s!("PdhOpenQueryW"))?);
            let add_fn: PdhAddEnglishCounterWFn =
                std::mem::transmute(GetProcAddress(lib, s!("PdhAddEnglishCounterW"))?);
            let collect_fn: PdhCollectQueryDataFn =
                std::mem::transmute(GetProcAddress(lib, s!("PdhCollectQueryData"))?);
            let get_val_fn: PdhGetFormattedCounterValueFn =
                std::mem::transmute(GetProcAddress(lib, s!("PdhGetFormattedCounterValue"))?);

            let mut query: *mut c_void = std::ptr::null_mut();
            if open_fn(PCWSTR::null(), 0, &mut query) != 0 || query.is_null() {
                return None;
            }
            let mut idle = std::ptr::null_mut();
            let mut read = std::ptr::null_mut();
            let mut write = std::ptr::null_mut();
            let _ = add_fn(query, w!("\\PhysicalDisk(_Total)\\% Idle Time"), 0, &mut idle);
            let _ = add_fn(
                query,
                w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec"),
                0,
                &mut read,
            );
            let _ = add_fn(
                query,
                w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec"),
                0,
                &mut write,
            );
            let _ = collect_fn(query);
            Some(Self {
                _lib: lib,
                query,
                idle_counter: idle,
                read_counter: read,
                write_counter: write,
                collect_fn,
                get_val_fn,
                primed: true,
            })
        }
    }

    fn sample(&mut self) -> (f64, u64, u64) {
        const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
        // SAFETY: calling valid PDH query handle.
        unsafe {
            if (self.collect_fn)(self.query) != 0 || !self.primed {
                self.primed = true;
                return (0.0, 0, 0);
            }
            let read_one = |counter: *mut c_void| -> f64 {
                if counter.is_null() {
                    return 0.0;
                }
                let mut val = PdhFmtCounterValue::default();
                let st = (self.get_val_fn)(counter, PDH_FMT_DOUBLE, std::ptr::null_mut(), &mut val);
                if st == 0 && val.status == 0 && val.double_value.is_finite() {
                    val.double_value
                } else {
                    0.0
                }
            };
            let idle = read_one(self.idle_counter).clamp(0.0, 100.0);
            let active = ((100.0 - idle) * 10.0).round() / 10.0;
            let read_bps = read_one(self.read_counter).max(0.0) as u64;
            let write_bps = read_one(self.write_counter).max(0.0) as u64;
            (active, read_bps, write_bps)
        }
    }
}

struct PerfState {
    prev_cores: Vec<SysProcPerfInfo>,
    last_core_pcts: Vec<f64>,
    last_cpu_total: f64,
    cpu_hist: VecDeque<f64>,
    mem_hist: VecDeque<f64>,
    disk_hist: VecDeque<f64>,
    net_hist_kbps: VecDeque<f64>,
    disk_pdh: Option<PdhDiskState>,
    prev_net: HashMap<u64, (u64, u64)>,
    prev_net_time: Option<Instant>,
    last_snapshot: PerformanceSnapshotVO,
    last_sampled_at: Option<Instant>,
}

impl Default for PerfState {
    fn default() -> Self {
        Self {
            prev_cores: Vec::new(),
            last_core_pcts: Vec::new(),
            last_cpu_total: 0.0,
            cpu_hist: VecDeque::with_capacity(HISTORY_LEN + 1),
            mem_hist: VecDeque::with_capacity(HISTORY_LEN + 1),
            disk_hist: VecDeque::with_capacity(HISTORY_LEN + 1),
            net_hist_kbps: VecDeque::with_capacity(HISTORY_LEN + 1),
            disk_pdh: PdhDiskState::try_init(),
            prev_net: HashMap::new(),
            prev_net_time: None,
            last_snapshot: PerformanceSnapshotVO::default(),
            last_sampled_at: None,
        }
    }
}

static PERF_STATE: OnceLock<Mutex<PerfState>> = OnceLock::new();

fn query_per_core_raw() -> Vec<SysProcPerfInfo> {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 256);
    let mut buf = vec![SysProcPerfInfo::default(); cores];
    let mut ret_len = 0u32;
    let byte_len = (buf.len() * size_of::<SysProcPerfInfo>()) as u32;
    // SAFETY: querying SystemProcessorPerformanceInformation into aligned array.
    let status = unsafe {
        NtQuerySystemInformation(
            SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION,
            buf.as_mut_ptr().cast(),
            byte_len,
            &mut ret_len,
        )
    };
    if status < 0 {
        return Vec::new();
    }
    let count = (ret_len as usize) / size_of::<SysProcPerfInfo>();
    buf.truncate(count.min(cores));
    buf
}

fn default_egress_if_index() -> Option<u32> {
    let dest = SOCKADDR_INET {
        Ipv4: SOCKADDR_IN {
            sin_family: AF_INET,
            ..Default::default()
        },
    };
    let mut idx = 0u32;
    // SAFETY: querying default IPv4 route interface index.
    let st = unsafe { GetBestInterfaceEx((&dest as *const SOCKADDR_INET).cast(), &mut idx) };
    (st == 0 && idx != 0).then_some(idx)
}

fn collect_net_adapters(
    prev: &mut HashMap<u64, (u64, u64)>,
    prev_time: &mut Option<Instant>,
) -> (u64, u64, Vec<NetAdapterVO>) {
    let mut table = std::ptr::null_mut();
    // SAFETY: GetIfTable2 allocates owned MIB_IF_TABLE2 freed below.
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return (0, 0, Vec::new());
    }
    let now = Instant::now();
    let elapsed = prev_time
        .map(|t| now.duration_since(t).as_secs_f64())
        .unwrap_or(0.0);
    let def_idx = default_egress_if_index();

    // SAFETY: reading NumEntries rows from owned table.
    let rows = unsafe {
        std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        )
    };

    const HARDWARE_FLAG: u8 = 1;
    const FILTER_FLAG: u8 = 2;

    let mut adapters = Vec::new();
    let mut next_prev = HashMap::new();
    let mut total_rx = 0u64;
    let mut total_tx = 0u64;

    for row in rows {
        if row.OperStatus != IfOperStatusUp
            || row.Type == IF_TYPE_SOFTWARE_LOOPBACK
            || (row.Type == IF_TYPE_TUNNEL && def_idx != Some(row.InterfaceIndex))
            || (row.InterfaceAndOperStatusFlags._bitfield & FILTER_FLAG != 0)
        {
            continue;
        }
        // SAFETY: InterfaceLuid.Value is a plain u64 union field.
        let luid = unsafe { row.InterfaceLuid.Value };
        let desc = decode_utf16_nul(&row.Description);
        let alias = decode_utf16_nul(&row.Alias);
        let name = if alias.is_empty() { desc.clone() } else { alias };
        let is_hw = (row.InterfaceAndOperStatusFlags._bitfield & HARDWARE_FLAG != 0)
            && !is_virtual_name(&name, &desc);
        let is_def = def_idx == Some(row.InterfaceIndex);
        let rx_now = row.InOctets;
        let tx_now = row.OutOctets;
        next_prev.insert(luid, (rx_now, tx_now));

        let (rx_bps, tx_bps) = if elapsed >= 0.2
            && let Some(&(prx, ptx)) = prev.get(&luid)
            && rx_now >= prx
            && tx_now >= ptx
        {
            (
                ((rx_now - prx) as f64 / elapsed) as u64,
                ((tx_now - ptx) as f64 / elapsed) as u64,
            )
        } else {
            (0, 0)
        };

        if is_hw || is_def {
            total_rx = total_rx.saturating_add(rx_bps);
            total_tx = total_tx.saturating_add(tx_bps);
        }

        adapters.push(NetAdapterVO {
            name,
            description: desc,
            is_hardware: is_hw,
            is_default_egress: is_def,
            rx_bytes_per_sec: rx_bps,
            tx_bytes_per_sec: tx_bps,
            link_speed_mbps: row.ReceiveLinkSpeed.max(row.TransmitLinkSpeed) / 1_000_000,
        });
    }

    // SAFETY: freeing owned GetIfTable2 allocation.
    unsafe {
        FreeMibTable(table.cast());
    }
    *prev = next_prev;
    *prev_time = Some(now);

    adapters.sort_by(|a, b| {
        b.is_default_egress
            .cmp(&a.is_default_egress)
            .then_with(|| b.is_hardware.cmp(&a.is_hardware))
            .then_with(|| {
                (b.rx_bytes_per_sec + b.tx_bytes_per_sec)
                    .cmp(&(a.rx_bytes_per_sec + a.tx_bytes_per_sec))
            })
    });
    (total_rx, total_tx, adapters)
}

fn is_virtual_name(name: &str, desc: &str) -> bool {
    let low = format!("{name} {desc}").to_ascii_lowercase();
    [
        "vethernet",
        "virtual",
        "vmware",
        "hyper-v",
        "wsl",
        "wintun",
        "tap-windows",
        "mihomo",
        "clash",
        "tailscale",
        "wireguard",
        "sing-box",
    ]
    .iter()
    .any(|k| low.contains(k))
}

fn push_ring(q: &mut VecDeque<f64>, val: f64) {
    q.push_back(val);
    while q.len() > HISTORY_LEN {
        q.pop_front();
    }
}

/// 采集完整多维性能监控快照（内置 750ms 采样节流，避免重复刷新导致差值归零）
pub fn sample_performance_snapshot() -> PerformanceSnapshotVO {
    let lock = PERF_STATE.get_or_init(|| Mutex::new(PerfState::default()));
    let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());

    if let Some(at) = st.last_sampled_at
        && at.elapsed().as_millis() < 750
        && !st.last_snapshot.per_core_cpu.is_empty()
    {
        return st.last_snapshot.clone();
    }

    // 1. 每逻辑核 CPU 占用率
    let cur_cores = query_per_core_raw();
    if !cur_cores.is_empty() {
        if st.prev_cores.len() == cur_cores.len() {
            let mut pcts = Vec::with_capacity(cur_cores.len());
            let mut sum = 0.0f64;
            for (prev, cur) in st.prev_cores.iter().zip(cur_cores.iter()) {
                let d_idle = cur.idle_time.saturating_sub(prev.idle_time).max(0) as f64;
                let d_kern = cur.kernel_time.saturating_sub(prev.kernel_time).max(0) as f64;
                let d_user = cur.user_time.saturating_sub(prev.user_time).max(0) as f64;
                let d_tot = d_kern + d_user;
                let pct = if d_tot > 0.0 {
                    (((d_tot - d_idle).max(0.0) / d_tot) * 1000.0).round() / 10.0
                } else {
                    0.0
                }
                .clamp(0.0, 100.0);
                sum += pct;
                pcts.push(pct);
            }
            st.last_cpu_total = ((sum / pcts.len() as f64) * 10.0).round() / 10.0;
            st.last_core_pcts = pcts;
        } else if st.last_core_pcts.is_empty() {
            st.last_core_pcts = vec![0.0; cur_cores.len()];
        }
        st.prev_cores = cur_cores;
    }
    let cpu_total = st.last_cpu_total;
    push_ring(&mut st.cpu_hist, cpu_total);

    // 2. 内存组成（GetPerformanceInfo）
    let mut pi = PERFORMANCE_INFORMATION {
        cb: size_of::<PERFORMANCE_INFORMATION>() as u32,
        ..Default::default()
    };
    let (
        mem_total,
        mem_avail,
        mem_used,
        commit_total,
        commit_limit,
        sys_cache,
        kern_paged,
        kern_nonpaged,
    ) = if unsafe { GetPerformanceInfo(&mut pi, pi.cb) }.is_ok() {
        let page = pi.PageSize as u64;
        let pt = (pi.PhysicalTotal as u64).saturating_mul(page);
        let pa = (pi.PhysicalAvailable as u64).saturating_mul(page);
        (
            pt,
            pa,
            pt.saturating_sub(pa),
            (pi.CommitTotal as u64).saturating_mul(page),
            (pi.CommitLimit as u64).saturating_mul(page),
            (pi.SystemCache as u64).saturating_mul(page),
            (pi.KernelPaged as u64).saturating_mul(page),
            (pi.KernelNonpaged as u64).saturating_mul(page),
        )
    } else {
        (0, 0, 0, 0, 0, 0, 0, 0)
    };
    let mem_pct = if mem_total > 0 {
        (((mem_used as f64 / mem_total as f64) * 1000.0).round() / 10.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    push_ring(&mut st.mem_hist, mem_pct);

    // 3. 物理磁盘读写与活跃度
    let (disk_active, disk_read_bps, disk_write_bps) = match st.disk_pdh.as_mut() {
        Some(pdh) => pdh.sample(),
        None => (0.0, 0, 0),
    };
    push_ring(&mut st.disk_hist, disk_active);

    // 4. 活跃网卡吞吐
    let mut prev_net = std::mem::take(&mut st.prev_net);
    let mut prev_net_t = st.prev_net_time;
    let (net_rx_bps, net_tx_bps, adapters) = collect_net_adapters(&mut prev_net, &mut prev_net_t);
    st.prev_net = prev_net;
    st.prev_net_time = prev_net_t;
    let net_total_kbps = ((net_rx_bps + net_tx_bps) as f64 / 1024.0).min(100_000.0);
    // 归一化到 0..100 用于曲线绘制（动态上限 20 MB/s 或 100%）
    let net_curve_val = ((net_total_kbps / 2048.0) * 100.0).clamp(0.0, 100.0);
    push_ring(&mut st.net_hist_kbps, net_curve_val);

    let snap = PerformanceSnapshotVO {
        cpu_total_percent: st.last_cpu_total,
        per_core_cpu: st.last_core_pcts.clone(),
        cpu_history: st.cpu_hist.iter().copied().collect(),
        mem_used_bytes: mem_used,
        mem_avail_bytes: mem_avail,
        mem_total_bytes: mem_total,
        mem_percent: mem_pct,
        mem_history: st.mem_hist.iter().copied().collect(),
        commit_total_bytes: commit_total,
        commit_limit_bytes: commit_limit,
        system_cache_bytes: sys_cache,
        kernel_paged_bytes: kern_paged,
        kernel_nonpaged_bytes: kern_nonpaged,
        disk_active_percent: disk_active,
        disk_read_bps,
        disk_write_bps,
        disk_history: st.disk_hist.iter().copied().collect(),
        net_rx_bps,
        net_tx_bps,
        net_history_kbps: st.net_hist_kbps.iter().copied().collect(),
        adapters,
    };
    st.last_snapshot = snap.clone();
    st.last_sampled_at = Some(Instant::now());
    snap
}
