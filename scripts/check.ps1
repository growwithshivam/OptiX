# Local CI gate (no remote CI: the repo stays local). Runs every check the spec
# lists and exits 1 if any fails. Postgres must be running (dev-native start or
# pg_ctl) for the Rust integration tests, which use the disposable contentos_test DB.
#   powershell -ExecutionPolicy Bypass -File scripts\check.ps1 [-Audit] [-Skip web,python]
param([switch]$Audit, [string]$Skip = "")
$ErrorActionPreference = "Continue"
$Root = Split-Path -Parent $PSScriptRoot
$skipList = $Skip.Split(",") | Where-Object { $_ }
foreach ($line in Get-Content (Join-Path $Root ".env")) {
    if ($line -match '^\s*([A-Za-z_][A-Za-z0-9_]*)=(.*)$') { Set-Item "env:$($Matches[1])" ($Matches[2] -replace '^"(.*)"$', '$1') }
}
# Tests never call a live provider: blank every provider key that .env may hold.
foreach ($k in "VIDIQ_API_KEY", "OPENROUTER_API_KEY", "ELEVENLABS_API_KEY", "HF_TOKEN", "HUGGINGFACE_API_KEY", "GEMINI_API_KEY",
    "OPENAI_API_KEY", "ANTHROPIC_API_KEY", "YOUTUBE_API_KEY", "VIDEO_PROVIDER_API_KEY", "AUTH_DATABASE_URL",
    "STUDIO_S3_ACCESS_KEY", "STUDIO_S3_SECRET_KEY", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY", "DATABASE_URL",
    "RAZORPAY_KEY_ID", "RAZORPAY_KEY_SECRET", "RAZORPAY_WEBHOOK_SECRET", "CASHFREE_APP_ID", "CASHFREE_SECRET_KEY") { Set-Item "env:$k" "" }
$env:MOCK_PROVIDERS = "true"
# Twenty test programs compiled at once use up the memory of an 8 GB PC, and then good code fails.
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = "2" }
$env:TEST_DATABASE_URL = "postgres://contentos:$($env:POSTGRES_PASSWORD)@127.0.0.1:55432/contentos_test"
$env:PATH = "$env:USERPROFILE\.cargo\bin;" + [Environment]::GetEnvironmentVariable("PATH", "User") + ";" +
    [Environment]::GetEnvironmentVariable("PATH", "Machine")
. (Join-Path $PSScriptRoot "native-path.ps1")
$venv = Join-Path $Root ".native\venv\Scripts"
$results = [System.Collections.Generic.List[object]]::new()

function Invoke-Gate([string]$Group, [string]$Name, [string]$Dir, [scriptblock]$Cmd) {
    if ($skipList -contains $Group) { $results.Add([pscustomobject]@{ Gate = $Name; Result = "skipped"; Seconds = 0 }); return }
    Push-Location (Join-Path $Root $Dir)
    $t = [Diagnostics.Stopwatch]::StartNew()
    $log = Join-Path $env:TEMP ("check-" + ($Name -replace '[^a-z0-9]', '-') + ".log")
    # Reset first: a command that cannot start leaves the last exit code, which would read as a pass.
    $global:LASTEXITCODE = $null
    try { & $Cmd *> $log } catch { "$_" | Out-File $log -Append; $global:LASTEXITCODE = 1 }
    $ok = $global:LASTEXITCODE -eq 0
    Pop-Location
    $results.Add([pscustomobject]@{ Gate = $Name; Result = $(if ($ok) { "pass" } else { "FAIL ($log)" }); Seconds = [int]$t.Elapsed.TotalSeconds })
}

Invoke-Gate rust "cargo fmt --check" "backend\services\core-api" { cargo fmt --check }
Invoke-Gate rust "cargo clippy -D warnings" "backend\services\core-api" { cargo clippy --all-targets -- -D warnings }
Invoke-Gate rust "cargo test" "backend\services\core-api" { cargo test -- --test-threads=1 }
Invoke-Gate python "ruff check" "backend" { & "$venv\ruff.exe" check . }
Invoke-Gate python "pytest worker-sdk" "backend\packages\worker-sdk" { & "$venv\pytest.exe" -q tests }
Invoke-Gate python "pytest ai-worker" "backend\services\ai-worker" { $env:PYTHONPATH = "."; & "$venv\pytest.exe" -q tests }
Invoke-Gate python "pytest media-worker" "backend\services\media-worker" { $env:PYTHONPATH = "."; & "$venv\pytest.exe" -q tests }
Invoke-Gate python "pytest ingest-worker" "backend\services\ingest-worker" { $env:PYTHONPATH = "."; & "$venv\pytest.exe" -q tests }
Invoke-Gate web "web typecheck" "frontend" { npm run typecheck }
Invoke-Gate web "web lint" "frontend" { npm run lint }
Invoke-Gate web "web test" "frontend" { npx vitest run }
Invoke-Gate web "web build" "frontend" { npm run build }
Invoke-Gate web "api types match openapi.yaml" "frontend" {
    $fresh = Join-Path $env:TEMP "optix-schema.d.ts"
    npx openapi-typescript ..\backend\packages\contracts\openapi.yaml -o $fresh
    if ($LASTEXITCODE -eq 0) { git diff --no-index --exit-code --ignore-cr-at-eol -- src/api/schema.d.ts $fresh }
}
if ($Audit) {
    # Needs network. cargo-audit / pip-audit are not installed here (see docs/ops/runbook.md).
    Invoke-Gate web "npm audit (prod, high+)" "frontend" { npm audit --omit=dev --audit-level=high }
}
$env:PYTHONPATH = $null

$results | Format-Table -AutoSize | Out-String | Write-Output
$failed = @($results | Where-Object { $_.Result -like "FAIL*" }).Count
if ($failed -gt 0) { Write-Output "$failed gate(s) failed"; exit 1 }
$skipped = @($results | Where-Object { $_.Result -eq "skipped" }).Count
if ($skipped -gt 0) { Write-Output "$($results.Count - $skipped) gates passed, $skipped NOT RUN"; exit 0 }
Write-Output "all $($results.Count) gates passed"
