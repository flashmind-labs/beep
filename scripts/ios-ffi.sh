#!/usr/bin/env bash
# Build beep-mobile-ffi for iOS device + simulator, generate Swift 6 bindings,
# and package apps/ios/Frameworks/BeepCore.xcframework.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT_DIR/target}"
GEN_DIR="$ROOT_DIR/apps/ios/Generated"
FRAMEWORKS_DIR="$ROOT_DIR/apps/ios/Frameworks"
XCFRAMEWORK="$FRAMEWORKS_DIR/BeepCore.xcframework"

# Match apps/ios/project.yml (iOS 17+) so clang/zstd/ring and rustc link cleanly.
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"

if command -v rustup >/dev/null 2>&1; then
    installed="$(rustup target list --installed)"
    for triple in aarch64-apple-ios aarch64-apple-ios-sim; do
        if ! grep -qx "$triple" <<<"$installed"; then
            rustup target add "$triple"
        fi
    done
fi

cargo build -p beep-mobile-ffi --release --target aarch64-apple-ios
cargo build -p beep-mobile-ffi --release --target aarch64-apple-ios-sim

IOS_LIB="$TARGET_DIR/aarch64-apple-ios/release/libbeep_mobile_ffi.a"
SIM_LIB="$TARGET_DIR/aarch64-apple-ios-sim/release/libbeep_mobile_ffi.a"

mkdir -p "$GEN_DIR" "$FRAMEWORKS_DIR"

cargo run -p beep-mobile-ffi --features bindgen-cli --bin uniffi-bindgen -- \
    generate \
    --library "$SIM_LIB" \
    --language swift \
    --out-dir "$GEN_DIR"

HEADERS_DIR="$(mktemp -d)"
trap 'rm -rf "$HEADERS_DIR"' EXIT

mv "$GEN_DIR/beep_mobile_ffiFFI.h" "$HEADERS_DIR/beep_mobile_ffiFFI.h"
mv "$GEN_DIR/beep_mobile_ffiFFI.modulemap" "$HEADERS_DIR/module.modulemap"

rm -rf "$XCFRAMEWORK"
xcodebuild -create-xcframework \
    -library "$IOS_LIB" \
    -headers "$HEADERS_DIR" \
    -library "$SIM_LIB" \
    -headers "$HEADERS_DIR" \
    -output "$XCFRAMEWORK"
