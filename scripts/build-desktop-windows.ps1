param([string[]]$CargoArgs = @())

$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
Push-Location $repo
$previousWrapper = $env:RUSTC_WRAPPER
try {
    if (-not $env:RUSTC_WRAPPER -and (Get-Command sccache -ErrorAction SilentlyContinue)) {
        $env:RUSTC_WRAPPER = 'sccache'
    }
    & cargo build -p beep-gpui --release --target x86_64-pc-windows-msvc @CargoArgs
    if ($LASTEXITCODE) { throw 'Windows desktop build failed' }
} finally {
    $env:RUSTC_WRAPPER = $previousWrapper
    Pop-Location
}
