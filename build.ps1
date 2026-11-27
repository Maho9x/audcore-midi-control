# Build script.
# Uses the bundled portable toolchain in ./toolchain when it exists, otherwise
# falls back to the cargo / gcc that are already on PATH.
# Keep this file ASCII-only (Windows PowerShell 5.1 reads scripts in the ANSI codepage).
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path

$cargo = Join-Path $root 'toolchain\cargo\bin\cargo.exe'
if (Test-Path $cargo) {
    $env:RUSTUP_HOME = Join-Path $root 'toolchain\rustup'
    $env:CARGO_HOME  = Join-Path $root 'toolchain\cargo'
    $env:PATH = (Join-Path $root 'toolchain\cargo\bin') + ';' + (Join-Path $root 'toolchain\mingw64\bin') + ';' + $env:PATH
} else {
    $cargo = 'cargo'
}

Push-Location $root
try {
    & $cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed (exit $LASTEXITCODE)" }
    $exe = Join-Path $root 'target\x86_64-pc-windows-gnu\release\audcore-midi-control.exe'
    $dist = Join-Path $root 'dist'
    New-Item -ItemType Directory -Force -Path $dist | Out-Null
    Copy-Item $exe (Join-Path $dist 'audcore-midi-control.exe') -Force
    $size = (Get-Item (Join-Path $dist 'audcore-midi-control.exe')).Length / 1MB
    "BUILD OK -> {0} ({1:N1} MB)" -f (Join-Path $dist 'audcore-midi-control.exe'), $size
}
finally {
    Pop-Location
}
