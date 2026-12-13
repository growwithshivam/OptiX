# Restore a backups\*.dump into a database (native stack). See docs/ops/backup-restore.md.
#   powershell -ExecutionPolicy Bypass -File scripts\restore.ps1 -File backups\contentos-....dump -Check
#     -Check: restore into a scratch database, compare row counts with the live one, then drop it.
#   powershell -ExecutionPolicy Bypass -File scripts\restore.ps1 -File ... -Database contentos -Force
#     Replaces the LIVE database. Stop the stack first (dev-native.ps1 stop, then start only Postgres).
param(
    [Parameter(Mandatory = $true)][string]$File,
    [string]$Database = "contentos_restore_check",
    [switch]$Check,
    [switch]$Force
)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Pg = Join-Path $Root ".native\pgsql\bin"
foreach ($line in Get-Content (Join-Path $Root ".env")) {
    if ($line -match '^\s*(POSTGRES_PASSWORD)=(.*)$') { $env:PGPASSWORD = $Matches[2] }
}
$conn = @("-h", "127.0.0.1", "-p", "55432", "-U", "contentos")
if ($Database -eq "contentos" -and -not $Force) { throw "refusing to overwrite the live database without -Force" }
if ($Check -and $Database -eq "contentos") { throw "-Check restores into a scratch database, not the live one" }

# Verify the dump before touching anything: the next step drops the database.
if (-not (Test-Path $File -PathType Leaf)) { throw "no such file: $File" }
& "$Pg\pg_restore.exe" --list $File | Out-Null
if ($LASTEXITCODE -ne 0) { throw "$File is not a readable backup" }
$sumFile = "$File.sha256"
if (Test-Path $sumFile) {
    $want = (Get-Content $sumFile).Split(" ")[0]
    $got = (Get-FileHash $File -Algorithm SHA256).Hash.ToLower()
    if ($want -ne $got) { throw "checksum mismatch for $File" }
    "checksum ok"
}

& "$Pg\dropdb.exe" @conn --if-exists $Database
if ($LASTEXITCODE -ne 0) { throw "dropdb failed (is the database in use?)" }
& "$Pg\createdb.exe" @conn $Database
& "$Pg\pg_restore.exe" @conn -d $Database --no-owner --exit-on-error $File
if ($LASTEXITCODE -ne 0) { throw "pg_restore failed ($LASTEXITCODE)" }
"restored $File into $Database"

if ($Check) {
    $q = "SELECT string_agg(t || '=' || n, ' ' ORDER BY t) FROM (
            SELECT 'workspaces' t, count(*) n FROM workspaces UNION ALL
            SELECT 'content_jobs', count(*) FROM content_jobs UNION ALL
            SELECT 'tasks', count(*) FROM tasks UNION ALL
            SELECT 'assets', count(*) FROM assets UNION ALL
            SELECT 'usage_ledger', count(*) FROM usage_ledger UNION ALL
            SELECT 'approvals', count(*) FROM approvals UNION ALL
            SELECT 'result_contracts', count(*) FROM result_contracts UNION ALL
            SELECT 'published_posts', count(*) FROM published_posts UNION ALL
            SELECT 'audit_events', count(*) FROM audit_events UNION ALL
            SELECT '_sqlx_migrations', count(*) FROM _sqlx_migrations) x"
    $restored = & "$Pg\psql.exe" @conn -d $Database -tAc $q
    $live = & "$Pg\psql.exe" @conn -d contentos -tAc $q
    "restored: $restored"
    "live:     $live"
    & "$Pg\dropdb.exe" @conn $Database
    if ($restored -ne $live) { "WARNING: counts differ (writes since the backup are expected on a running stack)"; exit 2 }
    "restore check passed"
}
