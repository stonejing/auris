<#
.SYNOPSIS
  开发模式：后端改了自动重新编译并重启，前端改了页面即时更新。

.DESCRIPTION
  同时启动两样东西，Ctrl+C 一起退出：
    - auris-server，由 cargo watch 盯着 crates/ 和 Cargo.toml，改了就重新编译、重启；
    - Vite 开发服务器，前端热更新，/api 转给 7341 端口的后端。
  默认用浏览器打开 http://localhost:5341 ；加 -Desktop 则打开桌面窗口，同样热更新。

.PARAMETER Desktop
  打开 Auris 桌面窗口（指向 Vite），而不是浏览器。关掉窗口即全部退出。

.PARAMETER NoOpen
  什么都不打开，只启动服务。
#>
param([switch]$Desktop, [switch]$NoOpen)

$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

$port = 7341

# The desktop app serves on the same port and keeps the same database open.
if (Get-Process auris -ErrorAction SilentlyContinue) {
    Write-Host '桌面版 Auris 正在运行，它和开发服务器用同一个端口和数据库。请先退出它（包括托盘图标），再运行这个脚本。' -ForegroundColor Yellow
    exit 1
}
if (Get-NetTCPConnection -LocalPort $port -State Listen -ErrorAction SilentlyContinue) {
    Write-Host "端口 $port 已被占用（可能已经有一个 auris-server 在跑）。" -ForegroundColor Yellow
    exit 1
}

cargo watch --version *> $null
if ($LASTEXITCODE -ne 0) {
    Write-Host '第一次运行：安装 cargo-watch…' -ForegroundColor Cyan
    cargo install cargo-watch --locked
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
if (-not (Test-Path web/node_modules)) {
    Write-Host '第一次运行：安装前端依赖…' -ForegroundColor Cyan
    npm --prefix web install
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}

function Test-Url([string]$url) {
    try { Invoke-WebRequest $url -TimeoutSec 1 -UseBasicParsing | Out-Null; return $true } catch { return $false }
}

function Wait-Url([string]$url, $proc, [string]$what) {
    while (-not (Test-Url $url)) {
        if ($proc.HasExited) { throw "$what 退出了，看上面的输出。" }
        Start-Sleep -Milliseconds 500
    }
}

# Start-Process joins its arguments without quoting, so they go as one string.
$server = Start-Process cargo -NoNewWindow -PassThru `
    -ArgumentList 'watch -q -w crates -w Cargo.toml -x "run -p auris-server"'
$vite = $null

try {
    Write-Host '正在编译并启动后端（第一次要久一点；编译出错会显示在上面，改好后自动重来）…' -ForegroundColor Cyan
    Wait-Url "http://127.0.0.1:$port/api/libraries" $server 'cargo watch'
    # npm is a .cmd script, which Start-Process cannot run directly.
    $vite = Start-Process cmd -NoNewWindow -PassThru -WorkingDirectory web -ArgumentList '/c npm run dev'
    Wait-Url 'http://localhost:5341/' $vite 'Vite'
    Write-Host '已启动。前端：http://localhost:5341  （Ctrl+C 退出）' -ForegroundColor Green

    if ($Desktop) {
        # The desktop app finds the port taken, so it opens a window instead of a second server.
        Write-Host '正在打开桌面窗口（第一次要编译一会儿）…' -ForegroundColor Cyan
        $env:AURIS_DEV_URL = 'http://localhost:5341/'
        cargo run -q -p auris-desktop
    }
    else {
        if (-not $NoOpen) { Start-Process 'http://localhost:5341/' }
        Wait-Process -Id $vite.Id
    }
}
finally {
    # Ctrl+C usually reaches both too; make sure nothing is left behind.
    foreach ($p in @($vite, $server)) {
        if ($p -and -not $p.HasExited) { taskkill /T /F /PID $p.Id 2>&1 | Out-Null }
    }
}
