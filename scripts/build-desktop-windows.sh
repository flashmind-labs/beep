#!/usr/bin/env bash
# Cross-build a portable Windows executable. Native builds use the PowerShell script.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ -z "${RUSTC_WRAPPER:-}" ]] && command -v sccache >/dev/null; then
    export RUSTC_WRAPPER=sccache
fi

cargo xwin build -p beep-gpui --release --locked --target x86_64-pc-windows-msvc
