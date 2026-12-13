# Screenshot dashboard routes at several widths with headless Chrome (dev only).
# Runs a throwaway Vite on :5199 and sends DEV_API_TOKEN with every request so pages load authenticated
# against the running core-api (start the stack first).
#   powershell -ExecutionPolicy Bypass -File scripts\ui-shots.ps1 -Out docs\ui\before -Routes "/jobs,/approvals" -Widths "1440,390"
# Routes and widths are comma-separated strings: -File cannot pass PowerShell arrays.
param(
    [string]$Out = "docs\ui\shots",
    [string]$Routes = "/jobs",
    [string]$Widths = "1440,1024,768,390",
    [switch]$Dark
)
if ($Dark) { $env:UI_SHOT_DARK = "1" }
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$chrome = @("C:\Program Files\Google\Chrome\Application\chrome.exe",
            "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $chrome) { throw "Chrome or Edge not found" }
$tok = ((Get-Content (Join-Path $Root ".env")) -match '^DEV_API_TOKEN=') -replace '^DEV_API_TOKEN=', ''
$env:UI_SHOT_TOKEN = $tok
$env:CORE_API_URL = "http://127.0.0.1:8080"
$web = Join-Path $Root "frontend"
$vite = Start-Process cmd.exe -ArgumentList "/c", "npx", "vite", "--host", "127.0.0.1", "--port", "5199", "--strictPort" `
    -WorkingDirectory $web -PassThru -WindowStyle Hidden
try {
    $deadline = (Get-Date).AddSeconds(40)
    while ($true) {
        try { Invoke-WebRequest http://127.0.0.1:5199/ -UseBasicParsing -TimeoutSec 2 | Out-Null; break }
        catch { if ((Get-Date) -gt $deadline) { throw "vite did not start" }; Start-Sleep -Milliseconds 500 }
    }
    $outDir = Join-Path $Root $Out
    New-Item -ItemType Directory -Force $outDir | Out-Null
    # ui-shot.mjs emulates the exact viewport over CDP (Chrome windows can't go below ~500px).
    foreach ($r in $Routes -split ",") {
        $name = ($r.Trim("/") -replace "[^A-Za-z0-9]+", "-") -replace "^$", "root"
        node (Join-Path $PSScriptRoot "ui-shot.mjs") $chrome "http://127.0.0.1:5199$r" (Join-Path $outDir $name) $Widths
    }
}
finally {
    cmd /c "taskkill /PID $($vite.Id) /T /F >nul 2>&1"
}
