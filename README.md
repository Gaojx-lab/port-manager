# Windows Port & Process Manager (`port-manager` Rust Direct2D 原生版 v3.0.0)

参考 [`XingLingQAQ/Velt`](https://github.com/XingLingQAQ/Velt) 架构重构的纯 Rust 原生 Windows 开发服务控制台。采用 **Rust Edition 2024 + 原生 Win32 无边框窗口 + Direct2D / DirectWrite 硬件加速自绘 UI**，彻底移除 Edge WebView2 与 Go 运行时依赖，完整保留并增强原 Go 版的六大核心业务模块。

## 1. 五 Crate 工作区架构（对标 Velt）

```text
D:\rust-spaces\port-manager
├── assets/
│   ├── app.ico                  # 多尺寸高清图标
│   └── app.manifest             # PerMonitorV2 DPI + CommonControls v6 清单
├── crates/
│   ├── pm-core                  # 底层 Win32 内核接口与 6 大领域业务引擎（零 UI 依赖）
│   ├── pm-state                 # 纯 Rust 快照状态仓、排行榜/树形/聚合投影、CSV 导出与多槽位文本输入状态机
│   ├── pm-win32                 # 无边框圆角窗口、Per-Monitor V2 DPI、托盘、全局热键、弹出菜单与桌面悬浮胶囊
│   ├── pm-ui                    # Direct2D / DirectWrite 渲染器、三套主题、7 大工作台页面与全套交互浮层
│   └── pm-app                   # 主消息循环、后台并发调度、CLI 自检与 windres 资源嵌入
├── build_release.ps1            # 一键编译发布单文件并运行无界面自检
└── plan.md                      # 重构方案、风险评估、验证基线与执行记录
```

## 2. 核心功能一览

- **三套像素级原生主题 × 浅/深模式**：内置 **Velt Paper**（顶部导航 + Cobalt Blue）、**WinUI 3 / Fluent**（可折叠左侧导航 + Mica 分层）与 **Neutral 极简灰**（Shadcn Zinc 描边卡片），支持应用内实时无闪烁切换。
- **Velt 原生增强交互**：指令面板（`Ctrl + K`）、高 DPI 置顶可拖拽**桌面悬浮胶囊（Floating Pill）**、系统托盘常驻与 Direct2D 自绘右键菜单、全局热键（`Ctrl + Alt + P`）。
- **首页快捷启动台**：项目启动排行 Top 10（分类/星标/搜索/多选批量启停）、2×2 全局实时状态卡片、脚本启动前三 Top 3。
- **多语言前后端项目启动器**：支持目录树/按组平铺双视图，自动识别 Node.js（五级包管理器证据链 `npm/pnpm/yarn/bun` + Monorepo `apps/*`）、Java Maven 单/多模块微服务（自动按 `<java.version>` 局部注入 `JDK 8/17/21`）、Maven Spring Boot 源码指纹四级增量秒开（JDK9+ `@argfile` 与 JDK8 Pathing Jar）、Gradle、Go、Python（`.venv`）与 `.NET`。
- **嵌入式 BAT 脚本工作台**：穿透 `.lnk` 快捷方式、智能解码 UTF-8/GBK、中间件端口推断、内核 `JobObject (KILL_ON_JOB_CLOSE)` 静默无黑框托管、防 `pause` 影子运行器、顺序编排及控制台+组件磁盘日志自动关联。
- **端口与进程实时遥测监控**：60s 整机 CPU/物理内存 Direct2D 连续面积曲线、按端口平铺/按进程聚合、按住 `Ctrl` 防跳行锁定、`SetTcpEntry` 不断进程单连接断开、调度优先级与 EcoQoS 效率模式、本地端口 TCP/HTTP 探活、常用端口收藏、四重防误杀红线及 UTF-8 BOM CSV 导出。
- **Velt 进程管理（Processes）**：全系统进程「按应用聚合 / 平铺 / 进程树」三视图、运行时语义标签（Node.js / Java / Python / Go / Rust / Chromium / IDE）、`*` / `?` 通配符检索、深度检查器（PEB 命令行 / CWD / 子进程 / 绑定端口）、结束进程树、调度优先级与 EcoQoS 效率模式。
- **Velt 性能监控（Performance）**：全逻辑处理器每核 CPU 负载矩阵 + 60s 曲线、物理/提交/系统缓存/内核分页与非分页池组成、物理磁盘读写吞吐与活跃度曲线、活跃网卡列表与上下行速率实时曲线。
- **Velt 开机启动应用管理（Startup）**：统一纳管 `HKCU/HKLM\...\Run` 与用户启动文件夹，支持启用/禁用、新增自启程序、受保护系统项拦截与安全移入回收站。
- **Velt Windows 服务管理（Services）**：通过 SCM 全量枚举系统服务，支持筛选、启动/停止/重启与切换启动类型（自动/手动/禁用），内置 30 项核心关键服务保护。
- **Velt 内存清理（Memory）**：物理/提交/系统缓存/内核池明细、温和/深度清理预设、内存占用阈值与定时周期自动清理、历史清理记录及托盘菜单一键清理。
- **文件与目录占用解锁器**：RestartManager + 进程镜像/PEB 当前目录双轨排查，支持直接将文件或目录拖入窗口一键解锁。
- **代理节点纯度检测与 v2rayN 评测**：只读副本加载 `guiNDB.db`（兼容 v6/v7）、Windows DPAPI 加密可选商业 API Key（与旧 Go 版密文 100% 互通）、`sing-box` 临时隔离实例、多源 IP 情报并发采集、IPv4/IPv6/DNS 泄漏、12 项 AI/流媒体/电商支付平台解锁及受控并发批量评测。
- **无缝配置兼容**：默认读写 `%APPDATA%\PortManager\` 下的 `projects.json`、`scripts.json`、`purity_config.json`，首次写入前自动备份至 `backup_before_rust/`，UI 偏好独立保存于 `rust_ui_settings.json`。

## 3. 快捷键一览

| 快捷键 | 功能说明 |
| :--- | :--- |
| `Ctrl + Alt + P` | **全局热键**：任意位置秒级呼出或隐藏主窗口至托盘 |
| `Ctrl + K` | 打开指令面板（支持页面跳转、主题/浮窗切换与项目快启） |
| `Ctrl + F` | 聚焦当前页面搜索输入框 |
| `Alt + 1 ~ 7` / `Ctrl + 1 ~ 7` | 在 7 大工作台页面间极速切换 |
| `Ctrl + ,` | 快速打开设置与配置备份页 |
| `Ctrl + Tab` / `Ctrl + Shift + Tab` | 循环前后切换主工作台 |
| `按住 Ctrl` | 在端口监控页临时冻结列表排序防跳行 |
| `F5` | 立即强制刷新当前全部实时状态 |
| `↑ / ↓` + `Enter` / `Delete` | 端口列表键盘选行、查看详情或终止进程 |
| `Esc` | 关闭当前浮层/弹窗或失焦输入框 |

## 4. 构建与验证（PowerShell）

```powershell
Set-Location -Path "D:\rust-spaces\port-manager"

# 1. 运行全工作区单元测试
$env:PATH = "D:\rust-spaces\.tools\llvm-mingw-20261202-ucrt-x86_64\bin;" + $env:PATH
cargo +stable-x86_64-pc-windows-gnullvm test --workspace -- --test-threads=1

# 2. 一键编译 Release 单文件 .\dist\PortManager.exe 并执行无界面核心引擎自检
powershell -ExecutionPolicy Bypass -File .\build_release.ps1

# 3. 静默启动至系统托盘（可选）
.\dist\PortManager.exe --minimized
```
