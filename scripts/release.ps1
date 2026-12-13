# Versioned deploy and rollback of core-api and the web pages on the native stack (ADR 0011).
# Releases live in .native\releases\<build>\ (gitignored); dev-native start runs
# .native\releases\current\core-api.exe and serves current\web when present. See docs/ops/runbook.md.
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 deploy    # check, backup, build, switch, verify
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 rollback  # back to the previous release
#   powershell -ExecutionPolicy Bypass -File scripts\release.ps1 list
# The stack must be running for deploy (it backs up the database first).
# The workers run from the working tree; roll them back with git.
param([ValidateSet("deploy", "rollback", "list")][string]$Action = "list", [switch]$SkipChecks)
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Rel = Join-Path $Root ".native\releases"
$History = Join-Path $Rel "history.txt"
$Dev = Join-Path $PSScriptRoot "dev-native.ps1"
$BuildDir = Join-Path $Root ".native\release-build"
New-Item -ItemType Directory -Force $Rel | Out-Null
$env:PATH = "$env:USERPROFILE\.cargo\bin;" + [Environment]::GetEnvironmentVariable("PATH", "User") + ";" +
    [Environment]::GetEnvironmentVariable("PATH", "Machine")
. (Join-Path $PSScriptRoot "native-path.ps1")

function Get-History { if (Test-Path $History) { @(Get-Content $History | Where-Object { $_ }) } else { @() } }

function Switch-To([string]$Build) {
    & $Dev stop
    $cur = Join-Path $Rel "current"
    if (Test-Path $cur) { Remove-Item -Recurse -Force $cur }
    Copy-Item -Recurse (Join-Path $Rel $Build) $cur
    & $Dev start
    $h = Invoke-RestMethod http://127.0.0.1:8080/health
    if ($h.build -ne $Build) { throw "running build is '$($h.build)', expected '$Build'" }
    "running $Build (version $($h.version))"
}

switch ($Action) {
    "list" {
        $h = @(Get-History)  # @(): a one-line history would otherwise come back as a bare string
        if (-not $h) { "no releases yet"; break }
        for ($i = 0; $i -lt $h.Count; $i++) { "{0} {1}" -f $(if ($i -eq $h.Count - 1) { "*" } else { " " }), $h[$i] }
    }
    "deploy" {
        $sha = (git -C $Root rev-parse --short HEAD).Trim()
        $dirty = (git -C $Root status --porcelain) -ne $null
        $build = if ($dirty) { "$sha-dirty-" + (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ") } else { $sha }
        if ((Get-History) -contains $build) { throw "$build is already deployed; nothing new to release" }
        if ($SkipChecks) { Write-Warning "releasing WITHOUT the quality checks (-SkipChecks)" }
        else {
            & powershell -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "check.ps1")
            if ($LASTEXITCODE -ne 0) { throw "quality checks failed; not deploying" }
        }
        $backup = & powershell -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "backup.ps1")
        if ($LASTEXITCODE -ne 0) { throw "backup failed; not deploying" }
        $backup
        $env:GIT_SHA = $build
        Push-Location (Join-Path $Root "backend\services\core-api")
        # Through cmd: PowerShell 5.1 turns cargo's progress lines on stderr into terminating errors.
        # Own target dir: the running stack may hold target\release\core-api.exe open.
        cmd /c "cargo build --release --locked --target-dir `"$BuildDir`" 2>&1"
        $ok = $LASTEXITCODE -eq 0
        Pop-Location
        $env:GIT_SHA = $null
        if (-not $ok) { throw "build failed; nothing changed" }
        $dir = New-Item -ItemType Directory -Force (Join-Path $Rel $build)
        Copy-Item (Join-Path $BuildDir "release\core-api.exe") $dir
        Push-Location (Join-Path $Root "frontend")
        cmd /c "npx vite build --outDir ..\.native\releases\$build\web 2>&1"
        $ok = $LASTEXITCODE -eq 0
        Pop-Location
        if (-not $ok) { Remove-Item -Recurse -Force $dir; throw "web build failed; nothing changed" }
        @{ build = $build; built_at_utc = (Get-Date).ToUniversalTime().ToString("o"); backup = "$backup" } |
            ConvertTo-Json | Set-Content (Join-Path $dir "release.json") -Encoding ascii
        $prev = @(Get-History) | Select-Object -Last 1
        Add-Content $History $build
        try { Switch-To $build }
        catch {
            "deploy check failed: $_"
            if ($prev) {
                "rolling back to $prev"
                $h = @(Get-History); $h[0..($h.Count - 2)] | Set-Content $History
                Switch-To $prev
            }
            exit 1
        }
    }
    "rollback" {
        $h = @(Get-History)
        if ($h.Count -lt 2) { throw "no earlier release to roll back to" }
        $prev = $h[$h.Count - 2]
        "rolling back $($h[-1]) -> $prev (database changes stay: a build from before 13 Dec 2026 won't start if one was added since; restore the pre-deploy backup then)"
        $h[0..($h.Count - 2)] | Set-Content $History
        Switch-To $prev
    }
}
