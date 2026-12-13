# Dot-sourced by dev-native.ps1 and release.ps1. Portable tools in .native\tools win over the system PATH,
# so a PC with nothing installed can still build and render. Empty or missing folders are skipped.
$tools = Join-Path (Split-Path -Parent $PSScriptRoot) ".native\tools"
if (Test-Path (Join-Path $tools "cargo\bin")) {
    $env:CARGO_HOME = Join-Path $tools "cargo"
    $env:RUSTUP_HOME = Join-Path $tools "rustup"
}
foreach ($d in "espeak\eSpeak NG", "ffmpeg\bin", "w64devkit\bin", "cargo\bin") {
    $p = Join-Path $tools $d
    if (Test-Path $p) { $env:PATH = "$p;$env:PATH" }
}
if (Test-Path (Join-Path $tools "espeak\eSpeak NG\espeak-ng-data")) {
    $env:ESPEAK_DATA_PATH = Join-Path $tools "espeak\eSpeak NG"
}
