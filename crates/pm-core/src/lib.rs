//! `pm-core`: PortManager 底层 Win32 内核接口与六大领域业务核心（零 UI / 窗口依赖）。

pub mod bat_manager;
pub mod bat_parser;
pub mod config;
pub mod fast_java;
pub mod model;
pub mod port_service;
pub mod project_detector;
pub mod project_manager;
pub mod purity;
pub mod store_util;
pub mod sys_memory;
pub mod sys_perf;
pub mod sys_processes;
pub mod sys_services;
pub mod sys_startup;
pub mod toolchain;
pub mod ui_settings;
pub mod v2rayn;
pub mod win_dpapi;
pub mod win_encoding;
pub mod win_filelock;
pub mod win_job;
pub mod win_net;
pub mod win_process;
pub mod win_proxy;
pub mod win_telemetry;

pub use bat_manager::BatManager;
pub use config::{APP_DESKTOP_TITLE, APP_NAME, APP_VERSION, AppError, AppResult};
pub use model::*;
pub use port_service::PortService;
pub use project_manager::ProjectManager;
pub use purity::PurityManager;
pub use win_encoding::{decode_utf16_nul, to_wide_null};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn four_layer_protection_blocks_kernel_self_and_critical_procs() {
        let svc = PortService::new();
        assert!(svc.get_protection_status(None, "").0);
        assert!(svc.get_protection_status(Some(0), "System Idle Process").0);
        assert!(svc.get_protection_status(Some(4), "System").0);
        assert!(svc.get_protection_status(Some(svc.self_pid()), "port-manager.exe").0);
        assert!(svc.get_protection_status(Some(99999), "lsass.exe").0);
        assert!(svc.get_protection_status(Some(99999), "EXPLORER.EXE").0);
        assert!(!svc.get_protection_status(Some(99999), "node.exe").0);
    }

    #[test]
    fn dpapi_roundtrip_preserves_secret_and_prefix() {
        let plain = "sk-test-abuseipdb-1234567890";
        let cipher = win_dpapi::protect_secret(plain).expect("DPAPI encrypt");
        assert!(cipher.starts_with("dpapi:"));
        let back = win_dpapi::unprotect_secret(&cipher).expect("DPAPI decrypt");
        assert_eq!(back, plain);
    }

    #[test]
    fn proxy_override_and_scheme_picker() {
        assert_eq!(
            win_proxy::pick_windows_proxy_entry("http=127.0.0.1:7890;https=127.0.0.1:7891", "https"),
            "127.0.0.1:7891"
        );
        assert_eq!(
            win_proxy::pick_windows_proxy_entry("socks=127.0.0.1:10808", "https"),
            "socks5://127.0.0.1:10808"
        );
        assert!(win_proxy::should_bypass_windows_proxy("localhost", ""));
        assert!(win_proxy::should_bypass_windows_proxy("intranet", "<local>"));
        assert!(win_proxy::should_bypass_windows_proxy(
            "api.internal.corp",
            "*.internal.corp;10.*"
        ));
        assert!(!win_proxy::should_bypass_windows_proxy(
            "api.openai.com",
            "*.internal.corp;<local>"
        ));
    }

    #[test]
    fn bat_parser_infers_nacos_and_flags() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_bat_test"));
        fs::create_dir_all(&tmp).unwrap();
        let bat_file = tmp.join("start-nacos.bat");
        fs::write(
            &bat_file,
            "@echo off\r\ntitle Nacos Local\r\nset MODE=standalone\r\ncd /d %~dp0\r\nstart startup.cmd -m %MODE%\r\ntimeout /t 3\r\npause\r\n",
        )
        .unwrap();

        let (prof, ok) = bat_parser::parse_script_profile(&bat_file.to_string_lossy());
        assert!(ok);
        assert_eq!(prof.title, "Nacos Local");
        assert!(prof.has_background_start);
        assert!(prof.has_pause);
        assert_eq!(prof.delay_seconds, 3);
        assert!(prof.inferred_ports.contains(&8848));
        assert!(prof.inferred_ports.contains(&9848));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn node_five_level_pm_detector_distinguishes_npm_and_pnpm() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_node_test"));
        let pnpm_dir = tmp.join("web-pnpm");
        let npm_dir = tmp.join("web-npm");
        fs::create_dir_all(&pnpm_dir).unwrap();
        fs::create_dir_all(&npm_dir).unwrap();

        fs::write(
            pnpm_dir.join("package.json"),
            r#"{"name":"web-pnpm","scripts":{"dev":"vite --port 5178"},"devDependencies":{"vite":"^5.0.0","vue":"^3.4.0"}}"#,
        )
        .unwrap();
        fs::write(pnpm_dir.join("pnpm-lock.yaml"), "lockfileVersion: '9.0'\n").unwrap();

        fs::write(
            npm_dir.join("package.json"),
            r#"{"name":"web-npm","scripts":{"dev":"vite"},"devDependencies":{"vite":"^5.0.0","react":"^18.0.0"}}"#,
        )
        .unwrap();
        fs::write(npm_dir.join("package-lock.json"), "{}\n").unwrap();

        let tc = ToolchainSummaryVO {
            npm_bin: "npm.cmd".into(),
            pnpm_bin: "pnpm.cmd".into(),
            ..Default::default()
        };
        let r1 = project_detector::detect_node_package_manager_for_dir(&pnpm_dir, &tc);
        let r2 = project_detector::detect_node_package_manager_for_dir(&npm_dir, &tc);
        assert_eq!(r1, "pnpm");
        assert_eq!(r2, "npm");

        let insp = project_detector::inspect_directory(&pnpm_dir.to_string_lossy()).unwrap();
        assert_eq!(insp.candidates.len(), 1);
        assert_eq!(insp.candidates[0].inferred_ports, vec![5178]);
        assert_eq!(insp.candidates[0].framework, "Vue 3 + Vite");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn fast_java_argfile_and_pathing_jar_generation() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_java_test"));
        fs::create_dir_all(&tmp).unwrap();
        let cp = vec![
            tmp.join("classes").to_string_lossy().into_owned(),
            r"D:\repo\spring-boot-3.2.0.jar".to_owned(),
        ];
        let argfile = tmp.join("app.argfile");
        fast_java::write_java_arg_file(&argfile, &cp).unwrap();
        let content = fs::read_to_string(&argfile).unwrap();
        assert!(content.starts_with("-cp \""));
        assert!(content.contains("spring-boot-3.2.0.jar"));

        let jar_path = tmp.join("app_pathing.jar");
        fast_java::write_pathing_jar(&jar_path, &cp).unwrap();
        assert!(jar_path.is_file());
        assert!(fs::metadata(&jar_path).unwrap().len() > 80);
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn purity_scoring_and_dns_leak_rules() {
        let mut rep = PurityReportVO {
            exit_ipv4: "1.2.3.4".into(),
            country_code: "US".into(),
            country: "United States".into(),
            is_datacenter: true,
            is_vpn: true,
            risk_score: 50,
            native_status: "broadcast".into(),
            dns_check: PurityDNSCheckVO {
                ok: true,
                dns_ip: "114.114.114.114".into(),
                dns_geo: "China - ChinaNet".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        purity::finalize_dns_leak_check(&mut rep.dns_check, "US", "United States");
        assert!(rep.dns_check.leak_suspect);

        purity::compute_purity_score(&mut rep);
        // 100 - 22(dc) - 12(vpn) - 14(risk>=45) - 8(broadcast) - 10(dns) = 34 -> Grade D
        assert_eq!(rep.score, 34);
        assert_eq!(rep.grade, "D");
        assert!(rep.deductions.len() >= 5);
    }

    #[test]
    fn atomic_json_write_roundtrip() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_json_test"));
        let fp = tmp.join("items.json");
        let data = vec![ScriptConfigItem {
            id: "bat_1".into(),
            name: "Redis".into(),
            path: r"D:\bat\redis.bat".into(),
            custom_ports: vec![6379],
            ..Default::default()
        }];
        store_util::write_json_atomic(&fp, &data).unwrap();
        let loaded: Vec<ScriptConfigItem> =
            serde_json::from_slice(&fs::read(&fp).unwrap()).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Redis");
        assert!(Path::new(&fp).is_file());
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn velt_five_system_modules_safety_and_helpers() {
        assert_eq!(sys_processes::classify_runtime_tag("node.exe", ""), "Node.js");
        assert_eq!(sys_processes::classify_runtime_tag("java.exe", ""), "Java / JVM");
        assert_eq!(
            sys_startup::format_startup_command(r"C:\Program Files\App\app.exe"),
            "\"C:\\Program Files\\App\\app.exe\""
        );
        assert!(sys_startup::is_protected_startup_item("SecurityHealth", ""));
        assert!(!sys_startup::is_protected_startup_item("MyTool", r"D:\tools\my.exe"));
        assert!(sys_services::is_critical_windows_service("RpcSs"));
        assert!(sys_services::is_critical_windows_service("WinDefend"));
        assert!(!sys_services::is_critical_windows_service("MyCustomService"));
        assert_eq!(sys_memory::memory_usage_percent(8_000, 16_000), 50);
        assert!(sys_memory::format_bytes_human(2 * 1024 * 1024 * 1024).contains("2.00 GB"));
    }
}
