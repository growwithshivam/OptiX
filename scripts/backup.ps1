# Back up the Content OS database (native stack) to backups\contentos-<UTC>.dump
# (pg_dump custom format: compressed, restorable table by table). See docs/ops/backup-restore.md.
#   powershell -ExecutionPolicy Bypass -File scripts\backup.ps1 [-Out backups]
# Object storage (rendered media) is NOT included: see the runbook.
param([string]$Out = "backups")
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Pg = Join-Path $Root ".native\pgsql\bin"
foreach ($line in Get-Content (Join-Path $Root ".env")) {
    if ($line -match '^\s*(POSTGRES_PASSWORD)=(.*)$') { $env:PGPASSWORD = $Matches[2] }
}
$dir = Join-Path $Root $Out
New-Item -ItemType Directory -Force $dir | Out-Null
$file = Join-Path $dir ("contentos-{0}.dump" -f (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ"))
& "$Pg\pg_dump.exe" -h 127.0.0.1 -p 55432 -U contentos -d contentos -Fc -f $file
if ($LASTEXITCODE -ne 0) { throw "pg_dump failed ($LASTEXITCODE)" }
$hash = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
"$hash  $(Split-Path -Leaf $file)" | Set-Content "$file.sha256" -Encoding ascii
"backup: $file ({0:N0} bytes) sha256 $hash" -f (Get-Item $file).Length
