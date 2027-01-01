# Cài thật bộ cài trên một máy Windows trống, xem nhân và phần phụ có chạy, rồi gỡ sạch.
# Chỉ chạy trên máy kiểm thử của GitHub: có cài và gỡ HRemote 4 trên máy đang chạy.
param([Parameter(Mandatory)][string]$Setup)
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'chỉ chạy trên máy kiểm thử của GitHub' }
$dir = "$env:ProgramFiles\HRemote4"
$base = 'http://127.0.0.1:27581'
$keyFile = "$env:ProgramData\HRemote4\local.key"

function Wait-For($what, $seconds, $check) {
    $end = (Get-Date).AddSeconds($seconds); $last = $null
    while ((Get-Date) -lt $end) {
        try { $got = & $check; if ($got) { Write-Host "đạt: $what"; return $got } } catch { $last = $_ }
        Start-Sleep -Milliseconds 500
    }
    throw "không đạt sau $seconds giây: $what ($last)"
}
function Run-Setup($setupArgs) {
    $p = Start-Process $Setup $setupArgs -PassThru
    if (-not $p.WaitForExit(150000)) { throw "bộ cài treo: $setupArgs" }
    if ($p.ExitCode) { throw "bộ cài trả về $($p.ExitCode): $setupArgs" }
}
function Call($path) {
    $key = (Get-Content $keyFile -Raw).Trim()
    Invoke-WebRequest "$base$path" -Headers @{ 'X-HRemote4-Local' = $key } -TimeoutSec 5 -UseBasicParsing
}

try {
    Run-Setup '/VERYSILENT --no-remote-unlock'
    Get-ChildItem $dir | Format-Table Name, Length | Out-String | Write-Host
    foreach ($f in 'HRemote4.exe', 'HRemote4.Tools.exe') { if (-not (Test-Path "$dir\$f")) { throw "thiếu $f" } }
    $status = Wait-For 'nhân trả lời' 40 { Call '/api/status' }
    Write-Host $status.Content
    $page = (Call '/').Content
    if ($page -notmatch 'openKeys') { throw 'trang điều khiển thiếu nút Bàn phím' }
    Wait-For 'phần phụ trả lời qua nhân' 40 { (Call '/api/tools').Content -match '"ok":\s*true' } | Out-Null
    Write-Host (Call '/api/apps').Content
    if ((Call '/viewer').Content -notmatch 'toolsButton') { throw 'trang cho máy tính thiếu nút Công cụ' }
    $view = (Call '/api/view?cursor=1').Content
    Write-Host $view
    if ($view -notmatch '"tag"') { throw 'phần phụ không báo khung đang xem' }
    if ($view -match '"screen"') {
        $s = ($view | ConvertFrom-Json).screen
        $body = @{ mon = 0; area = ($s -join ','); events = @(@{ t = 'move'; x = 0.5; y = 0.5 }) } | ConvertTo-Json -Depth 4
        $key = (Get-Content $keyFile -Raw).Trim()
        Invoke-WebRequest "$base/api/input" -Method Post -Body $body -ContentType 'application/json' -Headers @{ 'X-HRemote4-Local' = $key; Origin = $base } -TimeoutSec 5 -UseBasicParsing | Out-Null
        $c = ((Call '/api/view?cursor=1').Content | ConvertFrom-Json).cursor
        if ([Math]::Abs($c[0] - 0.5) -gt 0.01 -or [Math]::Abs($c[1] - 0.5) -gt 0.01) { throw "con trỏ không tới giữa màn hình: $c" }
    }
    # Cửa sổ Máy của tôi, Trình chiếu, Mở khóa: mở được, chụp từng trang để xem.
    Add-Type 'using System; using System.Runtime.InteropServices; public static class W { [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string c, IntPtr t); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr w, uint m, IntPtr a, IntPtr b); [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr w); [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr w, int id); }'
    Wait-For 'có cửa sổ Trình chiếu' 15 { [W]::FindWindow('HRemote4Tools', [IntPtr]::Zero) -ne [IntPtr]::Zero } | Out-Null
    $w = [W]::FindWindow('HRemote4Tools', [IntPtr]::Zero)
    [W]::PostMessage($w, 0x8002, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Wait-For 'cửa sổ Trình chiếu hiện ra' 10 { [W]::IsWindowVisible($w) } | Out-Null
    function Snap($name) {
        Start-Sleep -Milliseconds 1500
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $p = New-Object Drawing.Bitmap $b.Width, $b.Height
        $g = [Drawing.Graphics]::FromImage($p); $g.CopyFromScreen(0, 0, 0, 0, $p.Size)
        New-Item -ItemType Directory -Force "$env:RUNNER_TEMP\shots" | Out-Null; $p.Save("$env:RUNNER_TEMP\shots\$name.png")
    }
    $presentTab = 124; $settingsTab = 123; $presentOn = 143
    Snap 'may-cua-toi'
    [W]::PostMessage($w, 0x111, [IntPtr]$presentTab, [IntPtr]::Zero) | Out-Null
    [W]::PostMessage($w, 0x111, [IntPtr]$presentOn, [IntPtr]::Zero) | Out-Null; Snap 'trinh-chieu'
    [W]::PostMessage($w, 0x111, [IntPtr]$settingsTab, [IntPtr]::Zero) | Out-Null; Snap 'cai-dat'
    [W]::PostMessage($w, 0x111, [IntPtr]$presentOn, [IntPtr]::Zero) | Out-Null
    [W]::PostMessage($w, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null

    try { Invoke-WebRequest 'http://127.0.0.1:17591/api/tools' -TimeoutSec 5 -UseBasicParsing | Out-Null; $open = $true } catch { $open = $false }
    if ($open) { throw 'phần phụ nhận lệnh không có mã' }

    Get-Process HRemote4.Tools | Stop-Process -Force
    Wait-For 'phần phụ tự chạy lại' 40 { (Call '/api/tools').Content -match '"ok":\s*true' } | Out-Null

    Start-Sleep -Seconds 5
    Get-CimInstance Win32_Process -Filter "Name='HRemote4.exe'" | Format-Table ProcessId, CommandLine | Out-String -Width 200 | Write-Host
    $main = Get-CimInstance Win32_Process -Filter "Name='HRemote4.exe'" | Where-Object CommandLine -notmatch '--(watch|panel)'
    Stop-Process -Id $main.ProcessId -Force
    Wait-For 'nhân tự chạy lại sau khi bị tắt ngang' 60 {
        $now = Get-CimInstance Win32_Process -Filter "Name='HRemote4.exe'" | Where-Object CommandLine -notmatch '--(watch|panel)'
        $now -and $now.ProcessId -ne $main.ProcessId -and (Call '/api/status').StatusCode -eq 200
    } | Out-Null

    Run-Setup '/VERYSILENT --no-remote-unlock'
    Wait-For 'cài đè xong vẫn chạy' 40 { (Call '/api/tools').Content -match '"ok":\s*true' } | Out-Null

    # Có phần Mở khóa từ xa: nhân chạy trong dịch vụ của Windows, phần phụ vẫn phải chạy cùng người dùng.
    Run-Setup '/VERYSILENT --remote-unlock'
    Wait-For 'chạy trong dịch vụ' 60 { (Call '/api/status').Content -match '"remoteUnlock":\s*true' } | Out-Null
    Wait-For 'phần phụ chạy cùng dịch vụ' 60 { (Call '/api/view').Content -match '"screen"' } | Out-Null

    Run-Setup '--uninstall /VERYSILENT'
    Wait-For 'gỡ xong không còn tiến trình' 30 { -not (Get-Process HRemote4, HRemote4.Tools -ErrorAction SilentlyContinue) } | Out-Null
    if (Test-Path "$dir\HRemote4.exe") { throw 'gỡ xong vẫn còn HRemote4.exe' }
    Write-Host 'đạt: cài, chạy, cài đè và gỡ'
} catch {
    Get-Process | Where-Object Name -like 'HRemote4*' | Format-Table Name, Id, StartTime | Out-String | Write-Host
    Get-ChildItem "$env:ProgramData\HRemote4", "$env:LOCALAPPDATA\HRemote4" -Recurse -ErrorAction SilentlyContinue | Format-Table FullName, Length | Out-String -Width 200 | Write-Host
    Get-ChildItem "$env:LOCALAPPDATA\HRemote4\Tools", "$env:ProgramData\HRemote4" -Filter *.log -Recurse -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "== $($_.FullName)"; Get-Content $_ -Tail 40 | Write-Host }
    throw
}
