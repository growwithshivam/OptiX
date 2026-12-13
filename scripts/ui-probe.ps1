# List console errors, exceptions and failed requests on dashboard routes with headless Chrome (dev only).
# Runs a throwaway Vite on :5198 and sends DEV_API_TOKEN with every request so pages load authenticated
# against the running core-api (start the stack first). Exits 1 when any page has a problem.
#   powershell -ExecutionPolicy Bypass -File scripts\ui-probe.ps1 -Routes "/,/jobs,/approvals"
param([string]$Routes = "/", [string]$Widths = "")
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$chrome = @("C:\Program Files\Google\Chrome\Application\chrome.exe",
            "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $chrome) { throw "Chrome or Edge not found" }
$tok = ((Get-Content (Join-Path $Root ".env")) -match '^DEV_API_TOKEN=') -replace '^DEV_API_TOKEN=', ''
$env:UI_SHOT_TOKEN = $tok
$env:CORE_API_URL = "http://127.0.0.1:8080"
$web = Join-Path $Root "frontend"
$vite = Start-Process cmd.exe -ArgumentList "/c", "npx", "vite", "--host", "127.0.0.1", "--port", "5198", "--strictPort" `
    -WorkingDirectory $web -PassThru -WindowStyle Hidden
$code = 1
try {
    $deadline = (Get-Date).AddSeconds(40)
    while ($true) {
        try { Invoke-WebRequest http://127.0.0.1:5198/ -UseBasicParsing -TimeoutSec 2 | Out-Null; break }
        catch { if ((Get-Date) -gt $deadline) { throw "vite did not start" }; Start-Sleep -Milliseconds 500 }
    }
    node (Join-Path $PSScriptRoot "ui-probe.mjs") $chrome "http://127.0.0.1:5198" $Routes $Widths
    $code = $LASTEXITCODE
}
finally {
    cmd /c "taskkill /PID $($vite.Id) /T /F >nul 2>&1"
}
exit $code
