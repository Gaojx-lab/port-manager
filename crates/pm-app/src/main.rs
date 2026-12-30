#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod worker;

use std::path::PathBuf;
use std::sync::Arc;

use pm_core::{
    APP_DESKTOP_TITLE, APP_VERSION, BatManager, PortService, ProjectManager, PurityManager,
    config::{CODE_PROTECTED_PROC, PROTOCOL_ALL},
    store_util::generate_id,
    win_dpapi::{protect_secret, unprotect_secret},
    win_process::{is_running_as_admin, set_app_user_model_id},
};
use pm_state::{ThemeId, ThemeMode};
use pm_ui::Theme;
use pm_win32::{
    SINGLE_INSTANCE_MUTEX, SingleInstanceGuard, WindowConfig, run_window, wake_existing_instance,
};

use app::AppHandler;
use worker::BackendHub;

fn run_self_test(report_out: Option<&str>) -> i32 {
    let tmp_dir = std::env::temp_dir().join(generate_id("pm_rust_selftest"));
    let _ = std::fs::create_dir_all(&tmp_dir);

    let port_svc = Arc::new(PortService::new());
    let bat_mgr = Arc::new(BatManager::new(
        Arc::clone(&port_svc),
        Some(tmp_dir.join("scripts.json")),
    ));
    let proj_mgr = Arc::new(ProjectManager::new(
        Arc::clone(&port_svc),
        Some(tmp_dir.join("projects.json")),
    ));
    let purity_mgr = Arc::new(PurityManager::new(Some(tmp_dir.clone())));

    let ports_res = port_svc.list_port_bindings(None, "", PROTOCOL_ALL, "ALL", true);
    let tel = port_svc.get_system_telemetry();
    let scripts_res = bat_mgr.list_scripts();
    let projs_res = proj_mgr.list_projects();
    let purity_cfg = purity_mgr.get_config();

    let self_kill = port_svc.kill_by_pid(std::process::id(), true, true);
    let sys_kill = port_svc.kill_by_pid(4, true, true);
    let self_protected = self_kill
        .as_ref()
        .err()
        .is_some_and(|e| e.code == CODE_PROTECTED_PROC);
    let sys_protected = sys_kill
        .as_ref()
        .err()
        .is_some_and(|e| e.code == CODE_PROTECTED_PROC);

    let test_mutex = format!(r"Local\PM_Rust_SelfTest_{}", std::process::id());
    let mut single_ok = false;
    if let Ok(Some(mut g1)) = SingleInstanceGuard::acquire(&test_mutex) {
        let dup_blocked = matches!(SingleInstanceGuard::acquire(&test_mutex), Ok(None));
        g1.release();
        let reacquired = matches!(SingleInstanceGuard::acquire(&test_mutex), Ok(Some(_)));
        single_ok = dup_blocked && reacquired;
    }

    let dpapi_ok = protect_secret("pm-selftest-key")
        .and_then(|c| unprotect_secret(&c))
        .is_ok_and(|p| p == "pm-selftest-key");

    let themes_ok = ThemeId::ALL.iter().all(|&tid| {
        let l = Theme::resolve(tid, ThemeMode::Light);
        let d = Theme::resolve(tid, ThemeMode::Dark);
        l.card_radius > 0.0 && d.card_radius > 0.0
    });

    let ports_ok = ports_res.is_ok();
    let (listening_count, scan_elapsed_ms) = match &ports_res {
        Ok(vo) => (vo.listening_count, vo.elapsed_ms),
        Err(_) => (0, 0.0),
    };
    let telemetry_ok = tel.memory_total_gb > 0.0 && tel.logical_cores > 0;
    let bat_ok = scripts_res.is_ok();
    let proj_ok = projs_res.is_ok();
    let purity_ok = !purity_cfg.has_abuseipdb_key;

    // 二期 Velt 五大系统引擎完整性核验
    let sys_proc_res = pm_core::sys_processes::list_system_processes(&port_svc);
    let sys_proc_ok = sys_proc_res
        .as_ref()
        .is_ok_and(|v| v.total_processes > 5);
    let perf_snap = pm_core::sys_perf::sample_performance_snapshot();
    let perf_ok = perf_snap.mem_total_bytes > 0 && !perf_snap.per_core_cpu.is_empty();
    let startup_res = pm_core::sys_startup::list_startup_items();
    let startup_ok = startup_res.is_ok();
    let services_res = pm_core::sys_services::list_windows_services();
    let services_ok = services_res.as_ref().is_ok_and(|v| !v.is_empty());
    let mem_ov = pm_core::sys_memory::query_memory_overview();
    let mem_ok = mem_ov.phys_total_bytes > 0;

    let all_ok = ports_ok
        && telemetry_ok
        && bat_ok
        && proj_ok
        && purity_ok
        && sys_proc_ok
        && perf_ok
        && startup_ok
        && services_ok
        && mem_ok
        && self_protected
        && sys_protected
        && single_ok
        && dpapi_ok
        && themes_ok;

    let report = serde_json::json!({
        "status": if all_ok { "OK" } else { "FAIL" },
        "engine": "rust-2024-win32-direct2d-native",
        "version": APP_VERSION,
        "is_admin": is_running_as_admin(),
        "listening_count": listening_count,
        "scan_elapsed_ms": scan_elapsed_ms,
        "telemetry_ready": telemetry_ok,
        "bat_engine_ready": bat_ok,
        "project_engine_ready": proj_ok,
        "purity_engine_ready": purity_ok,
        "velt_processes_ready": sys_proc_ok,
        "velt_processes_count": sys_proc_res.map(|v| v.total_processes).unwrap_or(0),
        "velt_perf_ready": perf_ok,
        "velt_perf_cores": perf_snap.per_core_cpu.len(),
        "velt_startup_ready": startup_ok,
        "velt_startup_count": startup_res.map(|v| v.len()).unwrap_or(0),
        "velt_services_ready": services_ok,
        "velt_services_count": services_res.map(|v| v.len()).unwrap_or(0),
        "velt_memory_ready": mem_ok,
        "dpapi_roundtrip_ok": dpapi_ok,
        "themes_ready": themes_ok,
        "single_instance_guard": single_ok,
        "self_protected": self_protected,
        "sys_protected": sys_protected,
    });

    let raw = serde_json::to_string_pretty(&report).unwrap_or_default();
    if let Some(out_path) = report_out {
        let p = PathBuf::from(out_path);
        if let Some(par) = p.parent() {
            let _ = std::fs::create_dir_all(par);
        }
        let _ = std::fs::write(&p, &raw);
    } else {
        println!("{raw}");
    }

    bat_mgr.shutdown_all();
    proj_mgr.shutdown_all();
    purity_mgr.shutdown_all();
    let _ = std::fs::remove_dir_all(&tmp_dir);

    if all_ok { 0 } else { 1 }
}

fn append_crash_log(tag: &str, detail: &str) {
    use std::io::Write;

    let logs_dir = pm_core::config::default_data_dir().join("logs");
    let _ = std::fs::create_dir_all(&logs_dir);
    let path = logs_dir.join("crash.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
        let thread = std::thread::current();
        let tname = thread.name().unwrap_or("unnamed");
        let _ = writeln!(
            f,
            "[{ts}] [v{APP_VERSION}] [pid={}] [thread={tname}] [{tag}] {detail}",
            std::process::id()
        );
    }
}

fn install_panic_log_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_owned());
        let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "<non-string panic payload>".to_owned()
        };
        append_crash_log("PANIC", &format!("{loc} | {msg}"));
        prev(info);
    }));
}

fn main() {
    install_panic_log_hook();

    let args: Vec<String> = std::env::args().collect();
    let mut self_test = false;
    let mut self_test_out: Option<String> = None;
    let mut start_minimized = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--self-test" => self_test = true,
            "--self-test-out" if i + 1 < args.len() => {
                self_test = true;
                self_test_out = Some(args[i + 1].clone());
                i += 1;
            }
            "--minimized" => start_minimized = true,
            _ => {}
        }
        i += 1;
    }

    set_app_user_model_id("antigravity.portmanager.rust.direct2d.3");

    if self_test {
        std::process::exit(run_self_test(self_test_out.as_deref()));
    }

    // 全局单实例保护：检测到已有运行实例时唤醒并前置已有窗口
    let _single_guard = match SingleInstanceGuard::acquire(SINGLE_INSTANCE_MUTEX) {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            let _ = wake_existing_instance();
            std::process::exit(0);
        }
        Err(_) => {
            let _ = wake_existing_instance();
            std::process::exit(0);
        }
    };

    let port_svc = Arc::new(PortService::new());
    let bat_mgr = Arc::new(BatManager::new(Arc::clone(&port_svc), None));
    let proj_mgr = Arc::new(ProjectManager::new(Arc::clone(&port_svc), None));
    let purity_mgr = Arc::new(PurityManager::new(None));

    let (hub, rx) = BackendHub::new(
        Arc::clone(&port_svc),
        Arc::clone(&bat_mgr),
        Arc::clone(&proj_mgr),
        Arc::clone(&purity_mgr),
    );

    let handler = match AppHandler::new(hub, rx) {
        Ok(h) => h,
        Err(e) => {
            append_crash_log("INIT_ERR", &e);
            std::process::exit(1);
        }
    };

    let priv_label = if is_running_as_admin() {
        "管理员模式"
    } else {
        "普通权限"
    };

    let cfg = WindowConfig {
        title: format!("{APP_DESKTOP_TITLE}  [{priv_label}]"),
        width: 1300,
        height: 840,
        min_width: 980,
        min_height: 640,
        start_minimized,
    };

    if let Err(e) = run_window(cfg, handler) {
        append_crash_log("WINDOW_ERR", &e);
        std::process::exit(1);
    }
}
