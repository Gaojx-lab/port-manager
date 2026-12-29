param(
    [switch]$RunSelfTest = $true,
    [switch]$CopyToDesktop = $true
)

$ErrorActionPreference = "Stop"
$ProjectRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location $ProjectRoot

$CargoArgs = @()
$LlvmMingw = Get-ChildItem "D:\rust-spaces\.tools" -Directory -Filter "llvm-mingw*" -ErrorAction SilentlyContinue | Select-Object -First 1
if ($LlvmMingw -and (Test-Path (Join-Path $LlvmMingw.FullName "bin\x86_64-w64-mingw32-clang.exe"))) {
    $env:PATH = "$(Join-Path $LlvmMingw.FullName 'bin');$env:PATH"
    $HasGnullvm = (rustup toolchain list) -match "stable-x86_64-pc-windows-gnullvm"
    if ($HasGnullvm) {
        $CargoArgs += "+stable-x86_64-pc-windows-gnullvm"
    }
}

Write-Output "[1/4] 正在编译纯 Rust + Direct2D 原生 Release 单文件 (port-manager.exe) ..."
& cargo @CargoArgs build --release --bin port-manager
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release 失败"
}

$MetaJson = & cargo @CargoArgs metadata --format-version 1 --no-deps | ConvertFrom-Json
$TargetDir = $MetaJson.target_directory
$BuildExe = Join-Path $TargetDir "release\port-manager.exe"
if (-not (Test-Path $BuildExe)) {
    throw "未找到构建产物: $BuildExe"
}

$DistDir = Join-Path $ProjectRoot "dist"
New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
$DistExe = Join-Path $DistDir "PortManager.exe"

Get-Process | Where-Object { $_.ProcessName -in @("端口管理工具", "PortManager", "port-manager") } | ForEach-Object {
    Write-Output "[INFO] 正在请求旧版窗口优雅关闭 (Name=$($_.ProcessName), PID=$($_.Id)) ..."
    $null = $_.CloseMainWindow()
    if (-not $_.WaitForExit(1500)) {
        Stop-Process -Id $_.Id -Force -ErrorAction SilentlyContinue
    }
}
Start-Sleep -Milliseconds 350

Copy-Item -Path $BuildExe -Destination $DistExe -Force

$SizeMb = [Math]::Round((Get-Item $DistExe).Length / 1MB, 2)
Write-Output "[2/4] 单文件编译完成: $DistExe ($SizeMb MB)"

if ($RunSelfTest) {
    $ReportPath = Join-Path $DistDir "selftest.json"
    if (Test-Path $ReportPath) { Remove-Item -Path $ReportPath -Force }
    Write-Output "[3/4] 正在运行无界面核心引擎完整性自检 ..."
    $proc = Start-Process -FilePath $DistExe -ArgumentList "--self-test-out", $ReportPath -Wait -PassThru -NoNewWindow
    if ($proc.ExitCode -ne 0) {
        throw "自检失败，退出码: $($proc.ExitCode)"
    }
    if (-not (Test-Path $ReportPath)) {
        throw "自检完成但未生成报告文件: $ReportPath"
    }
    Get-Content $ReportPath -Encoding UTF8
}

if ($CopyToDesktop) {
    $DesktopDir = [Environment]::GetFolderPath("Desktop")
    $DesktopExe = Join-Path $DesktopDir "端口管理工具.exe"
    Copy-Item -Path $DistExe -Destination $DesktopExe -Force
    Write-Output "[4/4] 已覆盖同步更新桌面程序: $DesktopExe ($SizeMb MB)"
}
