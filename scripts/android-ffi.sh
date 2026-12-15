#!/usr/bin/env bash
# Build beep-mobile-ffi Android JNI shared libraries (arm64-v8a, x86_64)
# and generate Kotlin 2 bindings under apps/android/app/src/main/java.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
JNI_DIR="$ROOT_DIR/apps/android/app/src/main/jniLibs"
JAVA_DIR="$ROOT_DIR/apps/android/app/src/main/java"

if ! command -v cargo-ndk >/dev/null 2>&1; then
    echo "cargo-ndk is required (install with: cargo install cargo-ndk)" >&2
    exit 1
fi

if command -v rustup >/dev/null 2>&1; then
    installed="$(rustup target list --installed)"
    for triple in aarch64-linux-android x86_64-linux-android; do
        if ! grep -qx "$triple" <<<"$installed"; then
            rustup target add "$triple"
        fi
    done
fi

mkdir -p "$JNI_DIR" "$JAVA_DIR"

cargo ndk -t arm64-v8a -t x86_64 -o "$JNI_DIR" build -p beep-mobile-ffi --release

# Release cdylibs strip .symtab via workspace profile; read UniFFI metadata from
# the unstripped static archive while keeping the library name beep_mobile_ffi.
META_LIB="$TARGET_DIR/aarch64-linux-android/release/libbeep_mobile_ffi.a"
if [[ ! -f "$META_LIB" ]]; then
    META_LIB="$JNI_DIR/arm64-v8a/libbeep_mobile_ffi.so"
fi

cargo run -p beep-mobile-ffi --features bindgen-cli --bin uniffi-bindgen -- \
    generate \
    --library "$META_LIB" \
    --language kotlin \
    --out-dir "$JAVA_DIR"
