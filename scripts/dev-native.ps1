# Run the whole stack natively on Windows (no Docker). Same services as compose.yaml:
# PostgreSQL :55432, SeaweedFS S3 :8333, Rust core-api :8080, ai-worker :8001,
# media-worker :8002, ingest-worker :8003, React UI :8088. Tools, data and logs live in .native/ (gitignored).
#
#   powershell -ExecutionPolicy Bypass -File scripts\dev-native.ps1 setup   # once
#   powershell -ExecutionPolicy Bypass -File scripts\dev-native.ps1 start
#   powershell -ExecutionPolicy Bypass -File scripts\dev-native.ps1 stop
#
# Prerequisites on PATH: rustup (GNU toolchain) + gcc, Python 3.12 (py -3.12),
# Node, ffmpeg, espeak-ng. Downloads expected in .native\downloads (pg.zip, weed.zip).
# To see page edits live while a release is running: cd frontend; npm run dev (http://localhost:5173).
param([ValidateSet("setup", "start", "stop", "status")][string]$Action = "start")
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$N = Join-Path $Root ".native"
$Logs = Join-Path $N "logs"
$PidFile = Join-Path $N "pids.txt"
$Pg = Join-Path $N "pgsql\bin"
$PgData = Join-Path $N "data\pg"
$Py = Join-Path $N "venv\Scripts\python.exe"
New-Item -ItemType Directory -Force $Logs | Out-Null

# Load .env into this process (child processes inherit it).
$envFile = Join-Path $Root ".env"
if (-not (Test-Path $envFile)) { throw ".env missing: copy .env.example to .env and set secrets" }
foreach ($line in Get-Content $envFile) {
    # neon init writes some values in double quotes; the quotes are not part of the value.
    if ($line -match '^\s*([A-Za-z_][A-Za-z0-9_]*)=(.*)$') { Set-Item "env:$($Matches[1])" ($Matches[2] -replace '^"(.*)"$', '$1') }
}
# neon init points DATABASE_URL at Neon. Accounts are read from there; the app's own data stays in the
# local Postgres below (ADR 0018).
if (-not $env:AUTH_DATABASE_URL -and $env:DATABASE_URL -match "\.neon\.tech") { $env:AUTH_DATABASE_URL = $env:DATABASE_URL }
# Native overrides of the container hostnames.
$env:DATABASE_URL = "postgres://contentos:$($env:POSTGRES_PASSWORD)@127.0.0.1:55432/contentos"
$env:CORE_API_URL = "http://127.0.0.1:8080"
$env:S3_ENDPOINT = "http://127.0.0.1:8333"
if (-not $env:S3_PUBLIC_ENDPOINT) { $env:S3_PUBLIC_ENDPOINT = "http://127.0.0.1:8333" }
if (-not $env:S3_BUCKET) { $env:S3_BUCKET = "contentos-dev" }
# Creator Studios keeps media in the Neon bucket named in backend\neon\neon.ts. neon init writes its keys as AWS_*,
# so copy them before AWS_* is pointed at the local store.
if (-not $env:STUDIO_S3_ENDPOINT -and $env:AWS_ENDPOINT_URL_S3) {
    $env:STUDIO_S3_ENDPOINT = $env:AWS_ENDPOINT_URL_S3
    $env:STUDIO_S3_BUCKET = "uploads"
    $env:STUDIO_S3_ACCESS_KEY = $env:AWS_ACCESS_KEY_ID
    $env:STUDIO_S3_SECRET_KEY = $env:AWS_SECRET_ACCESS_KEY
    $env:STUDIO_S3_REGION = $env:AWS_REGION
}
Remove-Item env:AWS_ENDPOINT_URL_S3 -ErrorAction SilentlyContinue
$env:AWS_ACCESS_KEY_ID = $env:S3_ACCESS_KEY
$env:AWS_SECRET_ACCESS_KEY = $env:S3_SECRET_KEY
$env:PROMPTS_DIR = Join-Path $Root "backend\prompts"
# Creator Editor and Opti Brain (ADR 0012): folders beside the code; their media stays outside git.
if (-not $env:EDITOR_HOME -and (Test-Path (Join-Path $Root "Editor\edit_reel.py"))) { $env:EDITOR_HOME = Join-Path $Root "Editor" }
if (-not $env:QEVIORA_BRAIN -and (Test-Path (Join-Path $Root "Opti Brain\vault"))) { $env:QEVIORA_BRAIN = Join-Path $Root "Opti Brain" }
if (-not $env:EDITOR_PYTHON) { $env:EDITOR_PYTHON = "python" }
if (-not $env:POLL_INTERVAL_SECONDS) { $env:POLL_INTERVAL_SECONDS = "0.5" }
if (-not $env:RUST_LOG) { $env:RUST_LOG = "info,tower_http=warn" }
# Re-read PATH so tools installed after this shell opened (winget, rustup) are found.
$env:PATH = "$env:USERPROFILE\.cargo\bin;" + [Environment]::GetEnvironmentVariable("PATH", "User") + ";" +
    [Environment]::GetEnvironmentVariable("PATH", "Machine")
$espeak = "C:\Program Files\eSpeak NG"
if (Test-Path $espeak) { $env:PATH = "$espeak;$env:PATH" }
. (Join-Path $PSScriptRoot "native-path.ps1")

function Start-Svc($name, $exe, $argList, $cwd, $extraEnv = @{}) {
    foreach ($k in $extraEnv.Keys) { Set-Item "env:$k" $extraEnv[$k] }
    $sp = @{ FilePath = $exe; WorkingDirectory = $cwd; PassThru = $true; WindowStyle = "Hidden"
        RedirectStandardOutput = (Join-Path $Logs "$name.out.log"); RedirectStandardError = (Join-Path $Logs "$name.err.log") }
    if ($argList.Count) { $sp.ArgumentList = $argList }  # Start-Process rejects an empty list
    $p = Start-Process @sp
    Add-Content $PidFile "$name=$($p.Id)"
    Write-Host "started $name (pid $($p.Id))"
}

function Wait-Http($url, $seconds) {
    $deadline = (Get-Date).AddSeconds($seconds)
    while ((Get-Date) -lt $deadline) {
        try { Invoke-WebRequest $url -UseBasicParsing -TimeoutSec 3 | Out-Null; return } catch { Start-Sleep -Milliseconds 700 }
    }
    throw "timed out waiting for $url (see .native\logs)"
}

switch ($Action) {
    "setup" {
        $dl = Join-Path $N "downloads"
        foreach ($p in @("pg.zip", (Join-Path $Pg "pg_ctl.exe"), $N), @("weed.zip", (Join-Path $N "weed\weed.exe"), (Join-Path $N "weed"))) {
            $zip = Join-Path $dl $p[0]
            if (Test-Path $p[1]) { continue }
            if (-not (Test-Path $zip)) { throw "put $($p[0]) in .native\downloads first (links in docs\project\SETUP.md)" }
            Expand-Archive $zip $p[2] -Force
        }
        if (-not (Test-Path $PgData)) {
            $pw = Join-Path $N "pgpw.tmp"
            Set-Content $pw $env:POSTGRES_PASSWORD -NoNewline -Encoding ascii
            & "$Pg\initdb.exe" -D $PgData -U contentos --pwfile=$pw -A scram-sha-256 -E UTF8 | Out-Null
            Remove-Item $pw
            & "$Pg\pg_ctl.exe" -D $PgData -o "-p 55432 -c listen_addresses=127.0.0.1" -l (Join-Path $Logs "postgres.log") -w start
            $env:PGPASSWORD = $env:POSTGRES_PASSWORD
            & "$Pg\createdb.exe" -h 127.0.0.1 -p 55432 -U contentos contentos
            & "$Pg\createdb.exe" -h 127.0.0.1 -p 55432 -U contentos contentos_test  # check.ps1 empties this one
            & "$Pg\pg_ctl.exe" -D $PgData -w stop
        }
        if (-not (Test-Path $Py)) { py -3.12 -m venv (Join-Path $N "venv") }
        & $Py -m pip install --disable-pip-version-check -q -r (Join-Path $Root "backend\packages\worker-sdk\requirements.lock") `
            -r (Join-Path $Root "backend\services\media-worker\requirements.lock") `
            -r (Join-Path $Root "backend\services\ingest-worker\requirements.lock")
        & $Py -m pip install --disable-pip-version-check -q --no-deps -e (Join-Path $Root "backend\packages\worker-sdk")
        Push-Location (Join-Path $Root "frontend"); npm ci; Pop-Location
        Push-Location (Join-Path $Root "backend\services\core-api"); cargo build --release --locked; Pop-Location
        Write-Host "setup done. Next: scripts\dev-native.ps1 start"
    }
    "start" {
        if (Test-Path $PidFile) { throw "already running (pids.txt exists). Run 'stop' first." }
        & "$Pg\pg_ctl.exe" -D $PgData -o "-p 55432 -c listen_addresses=127.0.0.1" -l (Join-Path $Logs "postgres.log") -w start
        New-Item -ItemType Directory -Force (Join-Path $N "data\s3") | Out-Null
        # Relative -dir: Start-Process does not quote args, and the repo path contains spaces.
        Start-Svc "s3" (Join-Path $N "weed\weed.exe") @("server", "-dir=data\s3", "-s3", "-s3.port=8333",
            "-master.volumeSizeLimitMB=256", "-volume.port=8081", "-ip=127.0.0.1", "-ip.bind=127.0.0.1") $N  # volume default 8080 clashes with core-api
        # A deployed release (scripts\release.ps1) wins over the latest local build.
        $api = Join-Path $N "releases\current\core-api.exe"
        if (-not (Test-Path $api)) { $api = Join-Path $Root "backend\services\core-api\target\release\core-api.exe" }
        Start-Svc "core-api" $api @() $Root @{ BIND_ADDR = "127.0.0.1:8080" }
        Wait-Http "http://127.0.0.1:8080/ready" 60
        Start-Svc "ai-worker" $Py @("-m", "uvicorn", "ai_worker.main:app", "--host", "127.0.0.1", "--port", "8001", "--no-access-log") `
            (Join-Path $Root "backend\services\ai-worker")
        Start-Svc "media-worker" $Py @("-m", "uvicorn", "media_worker.main:app", "--host", "127.0.0.1", "--port", "8002", "--no-access-log") `
            (Join-Path $Root "backend\services\media-worker")
        # Collects for Sources and Trend Radar. Practice data only, unless INGEST_LIVE_CONNECTORS names a connector.
        Start-Svc "ingest-worker" $Py @("-m", "uvicorn", "ingest_worker.main:app", "--host", "127.0.0.1", "--port", "8003", "--no-access-log") `
            (Join-Path $Root "backend\services\ingest-worker")
        # A release brings its own built pages. Without one, the development server shows every edit at once.
        $web = if (Test-Path (Join-Path $N "releases\current\web\index.html")) { @("preview", "--outDir", "..\.native\releases\current\web") } else { @() }
        Start-Svc "web" "cmd.exe" (@("/c", "npx", "vite") + $web + @("--host", "127.0.0.1", "--port", "8088", "--strictPort")) (Join-Path $Root "frontend")
        Wait-Http "http://127.0.0.1:8001/health" 60
        Wait-Http "http://127.0.0.1:8002/health" 60
        Wait-Http "http://127.0.0.1:8003/health" 60
        Wait-Http "http://127.0.0.1:8088/" 60
        Write-Host "`nUI:  http://localhost:8088   (sign in, or create an account)"
        Write-Host "API: http://localhost:8080   logs: .native\logs"
    }
    "stop" {
        if (Test-Path $PidFile) {
            foreach ($l in Get-Content $PidFile) {
                $name, $id = $l -split "=", 2
                # /T kills the child tree (cmd -> node, weed subprocesses).
                cmd /c "taskkill /PID $id /T /F >nul 2>&1"  # tolerate already-exited processes
                Write-Host "stopped $name"
            }
            Remove-Item $PidFile
        }
        cmd /c "`"$Pg\pg_ctl.exe`" -D `"$PgData`" -w stop >nul 2>&1"
        Write-Host "postgres stopped"
    }
    "status" {
        foreach ($u in "http://127.0.0.1:8080/ready", "http://127.0.0.1:8001/health", "http://127.0.0.1:8002/health", "http://127.0.0.1:8003/health", "http://127.0.0.1:8088/") {
            try { Invoke-WebRequest $u -UseBasicParsing -TimeoutSec 3 | Out-Null; Write-Host "UP   $u" } catch { Write-Host "DOWN $u" }
        }
    }
}
