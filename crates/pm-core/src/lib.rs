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
pub mod sys_reboot;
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
    fn bat_parser_handles_pushd_popd_blocks_without_corrupting_work_dir() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_bat_pushd_test"));
        fs::create_dir_all(&tmp).unwrap();
        let bat_file = tmp.join("start-batos.bat");
        let root_str = tmp.to_string_lossy().into_owned();
        let script = format!(
            "@echo off\r\n\
             cd /d \"{root_str}\"\r\n\
             if not exist \"backend\\.venv\" (\r\n\
                 pushd backend\r\n\
                 if errorlevel 1 (\r\n\
                     popd\r\n\
                     exit /b 1\r\n\
                 )\r\n\
                 popd\r\n\
             )\r\n\
             if \"%NEED_FE_BUILD%\"==\"1\" (\r\n\
                 pushd frontend >nul 2>&1\r\n\
                 if errorlevel 1 (\r\n\
                     popd\r\n\
                     exit /b 1\r\n\
                 )\r\n\
                 popd\r\n\
             )\r\n\
             cd /d %UNRESOLVED_TEST_DIR%\r\n\
             backend\\.venv\\Scripts\\python.exe -m uvicorn app.main:app --port 8010\r\n"
        );
        fs::write(&bat_file, script).unwrap();

        let (prof, ok) = bat_parser::parse_script_profile(&bat_file.to_string_lossy());
        assert!(ok);
        assert_eq!(
            bat_parser::clean_path_str(Path::new(&prof.effective_work_dir)).to_ascii_lowercase(),
            bat_parser::clean_path_str(&tmp).to_ascii_lowercase()
        );
        assert!(prof.inferred_ports.contains(&8010));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn script_url_inference_and_auto_start_store_compat() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_bat_url_autostart"));
        fs::create_dir_all(&tmp).unwrap();
        let bat_file = tmp.join("start-web.bat");
        fs::write(
            &bat_file,
            "@echo off\r\nset \"SERVER_PORT=8009\"\r\nrem API Docs: http://127.0.0.1:8009/docs\r\necho Web UI: http://0.0.0.0:%SERVER_PORT%/\r\n",
        )
        .unwrap();

        let (prof, ok) = bat_parser::parse_script_profile(&bat_file.to_string_lossy());
        assert!(ok);
        // 主页面应排在 /docs 之前，且 0.0.0.0 归一化为 127.0.0.1
        assert_eq!(prof.inferred_urls.first().map(String::as_str), Some("http://127.0.0.1:8009/"));
        assert!(prof.inferred_urls.iter().any(|u| u == "http://127.0.0.1:8009/docs"));

        // 手工地址优先级最高且与相同主机端口自动去重
        let merged = bat_manager::resolve_script_access_urls(
            "127.0.0.1:8009, http://127.0.0.1:5173",
            &prof,
            &["http://localhost:8009/".to_owned()],
            &[8009, 5353],
            &[8009],
        );
        assert_eq!(merged[0], "http://127.0.0.1:8009");
        assert_eq!(merged[1], "http://127.0.0.1:5173");
        assert_eq!(merged[2], "http://127.0.0.1:8009/docs");
        assert!(!merged.iter().any(|u| u.contains("5353")));

        // 旧版 scripts.json（无 auto_start / access_url 字段）应兼容反序列化并支持切换自启动
        let store_path = tmp.join("scripts.json");
        let legacy_json = serde_json::json!([{
            "id": "bat_legacy",
            "name": "Legacy",
            "path": bat_file.to_string_lossy(),
            "custom_ports": [8009],
            "learned_ports": [],
            "notes": "",
            "launch_count": 3,
            "created_at": "2026-12-01T00:00:00Z"
        }]);
        fs::write(&store_path, serde_json::to_string_pretty(&legacy_json).unwrap()).unwrap();

        let svc = std::sync::Arc::new(PortService::new());
        let mgr = BatManager::new(svc, Some(store_path));
        let list0 = mgr.list_scripts().unwrap();
        assert_eq!(list0.auto_start_count, 0);
        assert!(!list0.items[0].auto_start);

        let toggled = mgr.toggle_auto_start("bat_legacy").unwrap();
        assert!(toggled.auto_start);
        assert_eq!(mgr.list_scripts().unwrap().auto_start_count, 1);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn host_overview_and_uptime_formatting() {
        assert_eq!(win_telemetry::format_uptime_cn(45), "45秒");
        assert_eq!(win_telemetry::format_uptime_cn(125), "2分 05秒");
        assert_eq!(win_telemetry::format_uptime_cn(3_661), "1小时 01分 01秒");
        assert_eq!(win_telemetry::format_uptime_cn(90_061), "1天 01小时 01分 01秒");

        let tel = win_telemetry::get_system_telemetry_snapshot();
        assert!(!tel.host.hostname.is_empty());
        assert!(!tel.host.os_version.is_empty());
        assert!(!tel.host.cpu_model.is_empty());
        assert!(tel.host.uptime_seconds > 0);
        assert!(!tel.host.lan_ip.is_empty());
        assert!(!tel.host.disks.is_empty());
    }

    #[test]
    fn scheduled_reboot_parsing_and_loop_guard() {
        use chrono::{Local, NaiveDate, NaiveTime, TimeZone};

        assert_eq!(sys_reboot::parse_hhmm("4:05"), Some((4, 5)));
        assert_eq!(sys_reboot::parse_hhmm("23：59"), Some((23, 59)));
        assert_eq!(sys_reboot::parse_hhmm("24:00"), None);
        assert_eq!(sys_reboot::parse_hhmm("12:60"), None);
        assert_eq!(sys_reboot::format_countdown_hms(3_665), "01:01:05");
        assert_eq!(sys_reboot::format_countdown_hms(90_065), "1天 01:01:05");

        let base_date = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        let morning = Local
            .from_local_datetime(&base_date.and_time(NaiveTime::from_hms_opt(3, 0, 0).unwrap()))
            .earliest()
            .unwrap();
        // 今天 04:00 尚未到达，且已开机 > 5 分钟 -> 应安排在今天 04:00 (+3600s)
        let t1 = sys_reboot::next_daily_epoch_secs(4, 0, morning, 1200);
        assert_eq!(t1 - morning.timestamp(), 3600);

        // 今天 02:30 已过 -> 自动顺延至明天 02:30
        let t2 = sys_reboot::next_daily_epoch_secs(2, 30, morning, 1200);
        assert_eq!(t2 - morning.timestamp(), 23 * 3600 + 30 * 60);

        // 刚开机 60 秒且距离今天 03:05 仅剩 5 分钟 -> 防死循环顺延至明天 03:05
        let t3 = sys_reboot::next_daily_epoch_secs(3, 5, morning, 60);
        assert_eq!(t3 - morning.timestamp(), 24 * 3600 + 5 * 60);

        // 旧版 UiSettings JSON（缺少 reboot_* 字段）兼容反序列化
        let legacy: UiSettings = serde_json::from_str(r#"{"theme_id":"neutral"}"#).unwrap();
        assert_eq!(legacy.reboot_mode, "off");
        assert_eq!(legacy.reboot_target_epoch, 0);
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

    #[test]
    fn rust_single_crate_workspace_and_port_detector() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_rust_proj_test"));
        let single_dir = tmp.join("axum-demo");
        fs::create_dir_all(single_dir.join("src")).unwrap();
        fs::write(
            single_dir.join("Cargo.toml"),
            "[package]\nname = \"axum-demo\"\nversion = \"0.1.0\"\n\n[dependencies]\naxum = \"0.8\"\n",
        )
        .unwrap();
        fs::write(
            single_dir.join("src").join("main.rs"),
            "fn main() { let addr = \"127.0.0.1:8088\"; println!(\"{addr}\"); }\n",
        )
        .unwrap();

        let insp_single = project_detector::inspect_directory(&single_dir.to_string_lossy()).unwrap();
        assert_eq!(insp_single.candidates.len(), 1);
        let c0 = &insp_single.candidates[0];
        assert_eq!(c0.language, "Rust");
        assert_eq!(c0.framework, "Rust (Axum)");
        assert_eq!(c0.package_manager, "cargo");
        assert_eq!(c0.default_command, "cargo run");
        assert!(c0.available_scripts.iter().any(|s| s == "cargo run --release"));
        assert_eq!(c0.inferred_ports, vec![8088]);

        // Cargo Workspace（含 glob 展开、exclude、纯库 crate 跳过与自定义 [[bin]]）
        let ws_dir = tmp.join("rust-ws");
        fs::create_dir_all(ws_dir.join("crates").join("core-lib").join("src")).unwrap();
        fs::create_dir_all(ws_dir.join("crates").join("api-srv").join("src")).unwrap();
        fs::create_dir_all(ws_dir.join("crates").join("ignored").join("src")).unwrap();
        fs::write(
            ws_dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/ignored\"]\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("core-lib").join("Cargo.toml"),
            "[package]\nname = \"core-lib\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("core-lib").join("src").join("lib.rs"),
            "pub fn ok() -> bool { true }\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("api-srv").join("Cargo.toml"),
            "[package]\nname = \"api-srv\"\nversion = \"0.1.0\"\n\n[[bin]]\nname = \"api-daemon\"\npath = \"src/main.rs\"\n\n[dependencies]\nactix-web = \"4\"\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("api-srv").join("src").join("main.rs"),
            "fn main() {}\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("api-srv").join(".env"),
            "PORT=9090\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("ignored").join("Cargo.toml"),
            "[package]\nname = \"ignored\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            ws_dir.join("crates").join("ignored").join("src").join("main.rs"),
            "fn main() {}\n",
        )
        .unwrap();

        let insp_ws = project_detector::inspect_directory(&ws_dir.to_string_lossy()).unwrap();
        assert_eq!(insp_ws.candidates.len(), 1);
        let cw = &insp_ws.candidates[0];
        assert_eq!(cw.name, "api-daemon");
        assert_eq!(cw.sub_module, "crates/api-srv");
        assert_eq!(cw.framework, "Rust (Actix Web)");
        assert_eq!(cw.default_command, "cargo run -p api-srv --bin api-daemon");
        assert_eq!(cw.inferred_ports, vec![9090]);

        // 真实仓库自身识别校验：跳过 4 个纯库 crate，仅产出 port-manager 二进制
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let insp_self = project_detector::inspect_directory(&repo_root.to_string_lossy()).unwrap();
        assert_eq!(insp_self.candidates.len(), 1);
        assert_eq!(insp_self.candidates[0].language, "Rust");
        assert_eq!(insp_self.candidates[0].sub_module, "crates/pm-app");
        assert_eq!(
            insp_self.candidates[0].default_command,
            "cargo run -p pm-app --bin port-manager"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn python_uv_poetry_mixed_dir_and_toolchain_guards() {
        assert!(toolchain::is_windows_store_python_alias(
            r"C:\Users\Administrator\AppData\Local\Microsoft\WindowsApps\python.exe"
        ));
        assert!(!toolchain::is_windows_store_python_alias(
            r"D:\Program Files\Python\Python312\python.exe"
        ));

        let tc = toolchain::refresh_toolchains();
        assert!(!tc.cargo_bin.is_empty());
        assert!(!tc.rustc_bin.is_empty());
        assert!(!toolchain::is_windows_store_python_alias(&tc.python_bin));
        let proc_env = toolchain::build_process_env("", &std::collections::BTreeMap::new(), &tc);
        assert!(proc_env.iter().any(|(k, v)| k.eq_ignore_ascii_case("PYTHONIOENCODING") && v == "utf-8"));
        assert!(proc_env.iter().any(|(k, v)| k.eq_ignore_ascii_case("PYTHONUNBUFFERED") && v == "1"));

        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_py_proj_test"));

        // 1. FastAPI + uv + .env 端口推断
        let uv_dir = tmp.join("fastapi-uv");
        fs::create_dir_all(uv_dir.join("app")).unwrap();
        fs::write(
            uv_dir.join("pyproject.toml"),
            "[project]\nname = \"demo-api\"\ndependencies = [\"fastapi\", \"uvicorn\"]\n",
        )
        .unwrap();
        fs::write(uv_dir.join("uv.lock"), "version = 1\n").unwrap();
        fs::write(uv_dir.join("app").join("main.py"), "app = object()\n").unwrap();
        fs::write(uv_dir.join(".env"), "UVICORN_PORT=8011\n").unwrap();

        let insp_uv = project_detector::inspect_directory(&uv_dir.to_string_lossy()).unwrap();
        assert_eq!(insp_uv.candidates.len(), 1);
        let cuv = &insp_uv.candidates[0];
        assert_eq!(cuv.language, "Python");
        assert_eq!(cuv.name, "demo-api");
        assert_eq!(cuv.framework, "FastAPI (Uvicorn)");
        assert_eq!(cuv.inferred_ports, vec![8011]);
        assert!(cuv.default_command.contains("uvicorn app.main:app"));
        assert!(cuv.default_command.contains("--port 8011"));
        if !tc.uv_bin.is_empty() {
            assert_eq!(cuv.package_manager, "uv");
            assert_eq!(cuv.install_command, "uv sync");
            assert!(!cuv.deps_installed);
        }

        // 2. 同目录 Node + Python 混合项目不互相覆盖
        let mixed_dir = tmp.join("mixed-django-web");
        fs::create_dir_all(&mixed_dir).unwrap();
        fs::write(
            mixed_dir.join("package.json"),
            r#"{"name":"mixed-web","scripts":{"dev":"vite --port 5175"},"devDependencies":{"vite":"^5.0.0"}}"#,
        )
        .unwrap();
        fs::write(mixed_dir.join("manage.py"), "# django\n").unwrap();
        fs::write(mixed_dir.join("requirements.txt"), "django==5.1\n").unwrap();

        let insp_mix = project_detector::inspect_directory(&mixed_dir.to_string_lossy()).unwrap();
        assert_eq!(insp_mix.candidates.len(), 2);
        assert!(insp_mix.candidates.iter().any(|c| c.language.contains("Node")));
        let py_c = insp_mix
            .candidates
            .iter()
            .find(|c| c.language == "Python")
            .expect("mixed dir should detect Python");
        assert_eq!(py_c.framework, "Django");
        assert_eq!(py_c.sub_module, "python");

        // 3. pyproject.toml [project.scripts] 无根目录 main.py 也能识别
        let script_dir = tmp.join("poetry-cli-svc");
        fs::create_dir_all(&script_dir).unwrap();
        fs::write(
            script_dir.join("pyproject.toml"),
            "[project]\nname = \"svc-cli\"\n\n[project.scripts]\nstart-svc = \"svc_pkg.server:run\"\n\n[tool.poetry]\nname = \"svc-cli\"\n",
        )
        .unwrap();
        fs::write(script_dir.join("poetry.lock"), "# lock\n").unwrap();
        let insp_po = project_detector::inspect_directory(&script_dir.to_string_lossy()).unwrap();
        assert_eq!(insp_po.candidates.len(), 1);
        assert_eq!(insp_po.candidates[0].language, "Python");
        if !tc.poetry_bin.is_empty() {
            assert_eq!(insp_po.candidates[0].package_manager, "poetry");
            assert_eq!(insp_po.candidates[0].default_command, "poetry run start-svc");
            assert_eq!(insp_po.candidates[0].install_command, "poetry install");
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn umbrella_dir_detects_both_backend_and_custom_named_frontend() {
        let tmp = std::env::temp_dir().join(store_util::generate_id("pm_umbrella_test"));
        let back_dir = tmp.join("backend");
        let front_dir = tmp.join("zsjgjgd");
        let doc_dir = tmp.join("doc");
        fs::create_dir_all(&back_dir).unwrap();
        fs::create_dir_all(&front_dir).unwrap();
        fs::create_dir_all(&doc_dir).unwrap();

        fs::write(back_dir.join("go.mod"), "module example.com/demo\n\ngo 1.23\n").unwrap();
        fs::write(back_dir.join("main.go"), "package main\nfunc main() {}\n").unwrap();
        fs::write(
            front_dir.join("package.json"),
            r#"{"name":"zsjgjgd","scripts":{"dev":"vite"},"dependencies":{"vue":"^3.4.0"},"devDependencies":{"vite":"^5.2.0"}}"#,
        )
        .unwrap();

        let insp = project_detector::inspect_directory(&tmp.to_string_lossy()).unwrap();
        assert_eq!(insp.candidates.len(), 2);
        assert!(insp.candidates.iter().any(|c| c.category == "backend" && c.language == "Go"));
        assert!(
            insp.candidates
                .iter()
                .any(|c| c.category == "frontend" && c.name == "zsjgjgd" && c.sub_module == "zsjgjgd")
        );
        let _ = fs::remove_dir_all(&tmp);

        // 本机真实目录回归校验：D:\sxt-work\ydjg-service 同时识别 backend 与 zsjgjgd
        let real_ydjg = Path::new(r"D:\sxt-work\ydjg-service");
        if real_ydjg.is_dir() {
            let real_insp = project_detector::inspect_directory(&real_ydjg.to_string_lossy()).unwrap();
            assert!(
                real_insp.candidates.iter().any(|c| c.category == "backend"),
                "should detect backend in ydjg-service"
            );
            assert!(
                real_insp
                    .candidates
                    .iter()
                    .any(|c| c.category == "frontend" && c.name == "zsjgjgd"),
                "should detect zsjgjgd frontend in ydjg-service"
            );
        }
    }
}
