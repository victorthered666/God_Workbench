param(
    # 局域网部署模式：监听 0.0.0.0，同网段其他机器可通过 http://<本机IP>:8765 访问。
    # 暂不区分用户：局域网内任何机器都能使用全部功能（含删除项目与消耗 API 额度）。
    [switch]$Lan,
    [switch]$NoBrowser
)
$ErrorActionPreference = "Stop"
Set-Location -LiteralPath $PSScriptRoot
if (-not (Test-Path "target\release\gdd-harness.exe")) {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "Rust build failed" }
}
if ($Lan) {
    $env:GDD_HOST = "0.0.0.0"
    $port = if ($env:GDD_PORT) { $env:GDD_PORT } else { 8765 }
    # 放行防火墙端口（需要管理员；失败则打印手动命令）。
    $ruleName = "GDD Harness $port"
    $existing = netsh advfirewall firewall show rule name="$ruleName" 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $existing) {
        netsh advfirewall firewall add rule name="$ruleName" dir=in action=allow protocol=TCP localport=$port | Out-Null
        if ($LASTEXITCODE -ne 0) {
            Write-Warning "无法自动添加防火墙规则（需要管理员权限）。请以管理员运行："
            Write-Warning "  netsh advfirewall firewall add rule name=``"$ruleName``" dir=in action=allow protocol=TCP localport=$port"
        } else {
            Write-Host "已添加防火墙入站规则：$ruleName (TCP $port)"
        }
    }
    Write-Host "局域网部署模式已开启：启动后首页会显示可分享的访问地址。" -ForegroundColor Yellow
}
if ($NoBrowser) { $env:GDD_NO_BROWSER = "1" } else { $env:GDD_NO_BROWSER = "" }
& ".\target\release\gdd-harness.exe"
