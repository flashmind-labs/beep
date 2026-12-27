set dotenv-load

export NO_COLOR := "1"
export CARGO_TERM_COLOR := "never"

server_config := ".dev/android-server.toml"

# Run the native GPUI desktop app (`just gpui-run apart` uses dev data dir, `just gpui-run preview` uses offline preview data)
gpui-run mode="shared":
    cargo run -p beep-gpui -- {{ if os() == "macos" { "-ApplePersistenceIgnoreState YES -NSQuitAlwaysKeepsWindows NO" } else { "" } }} {{ if mode == "apart" { "--apart" } else if mode == "preview" { "--preview" } else { "" } }}

# Run the native GPUI headless benchmark
gpui-bench:
    cargo run -p beep-gpui -- --bench

# Format, lint, and test the native GPUI desktop and mobile FFI crates
gpui-check:
    cargo fmt -p beep-controller -p beep-gpui -p beep-mobile-ffi --check
    cargo clippy -p beep-controller -p beep-gpui -p beep-mobile-ffi --all-targets --no-deps -- -D warnings
    # The phones build without the desktop feature, which the line above turns on.
    cargo check -p beep-mobile-ffi
    cargo test -p beep-controller -p beep-mobile-ffi

# Build beep-mobile-ffi XCFramework and Swift 6 bindings for native iOS
ios-native-ffi:
    bash scripts/ios-ffi.sh

# Build beep-mobile-ffi JNI libraries and Kotlin 2 bindings for native Android
android-native-ffi:
    bash scripts/android-ffi.sh

# Build the server
build-server:
    cargo build --package beep-server

# Run the native GPUI desktop app from source (`just run apart` uses dev data, `just run preview` uses offline preview data)
run mode="shared":
    cargo run -p beep-gpui -- {{ if os() == "macos" { "-ApplePersistenceIgnoreState YES -NSQuitAlwaysKeepsWindows NO" } else { "" } }} {{ if mode == "apart" { "--apart" } else if mode == "preview" { "--preview" } else { "" } }}

# Run the native GPUI desktop app as an optimized release build keeping symbols and line numbers for profiling
run-release mode="shared":
    CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=line-tables-only cargo run -p beep-gpui --release -- {{ if os() == "macos" { "-ApplePersistenceIgnoreState YES -NSQuitAlwaysKeepsWindows NO" } else { "" } }} {{ if mode == "apart" { "--apart" } else if mode == "preview" { "--preview" } else { "" } }}

# Build the macOS desktop app bundle and DMG
desktop-build:
    cargo build -p beep-gpui --release
    bash scripts/bundle-macos-app.sh "${CARGO_TARGET_DIR:-target}/release/beep-gpui" "${CARGO_TARGET_DIR:-target}/release/bundle/macos/Beep.app"
    bash scripts/package-macos-dmg.sh "${CARGO_TARGET_DIR:-target}/release/bundle/macos/Beep.app" target/beep-macos.dmg

# Build the desktop DMG signed with a Developer ID from the keychain, with the native updater
desktop-build-signed:
    #!/usr/bin/env bash
    set -euo pipefail
    export APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:-Developer ID Application}"
    if ! security find-identity -v -p codesigning | grep -qF -- "$APPLE_SIGNING_IDENTITY"; then
        echo "no \"$APPLE_SIGNING_IDENTITY\" signing identity in the keychain" >&2
        exit 1
    fi

    bash scripts/download-sparkle.sh
    bash scripts/sign-sparkle.sh
    cargo build -p beep-gpui --release

    app="${CARGO_TARGET_DIR:-target}/release/bundle/macos/Beep.app"
    bash scripts/bundle-macos-app.sh --sparkle "${CARGO_TARGET_DIR:-target}/release/beep-gpui" "$app"
    codesign --verify --deep --strict "$app"
    bash scripts/package-macos-dmg.sh "$app" target/beep-macos.dmg

# Tag HEAD server-v<version> and push the tag
server-release version:
    #!/usr/bin/env bash
    set -euo pipefail
    [[ "{{version}}" =~ ^0\.[0-9]+\.[0-9]+$ ]] || { echo "version must be like 0.2.3: every app stays on 0.x until production is ready" >&2; exit 1; }
    [[ $(git branch --show-current) == main ]] || { echo "release from main" >&2; exit 1; }
    [[ -z $(git status --porcelain) ]] || { echo "commit or stash your changes first" >&2; exit 1; }
    python3 scripts/changelog.py notes {{version}} --path changelogs/server.md > /dev/null
    git tag -a "server-v{{version}}" -m "Beep server {{version}}"
    git push origin "server-v{{version}}"

# Bump selected apps, commit together and publish main plus their release tags.
# Examples: just patch desktop; just patch desktop beep-node beep-companion android ios; just patch all.
# Add --dry-run to fetch and check versions without creating a release.
[positional-arguments]
patch +apps:
    #!/usr/bin/env bash
    set -euo pipefail
    uv run --script scripts/release.py patch "$@"

# Bump selected apps to the next 0.x minor version and publish them.
# Include patch release notes since the preceding minor, plus pending entries.
[positional-arguments]
minor +apps:
    #!/usr/bin/env bash
    set -euo pipefail
    uv run --script scripts/release.py minor "$@"

# Release every app, or only the listed apps, with a patch bump.
[positional-arguments]
release *apps:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ $# == 0 ]]; then set -- all; fi
    uv run --script scripts/release.py patch "$@"

# Fail on an import cycle that the base revision does not have
deps base="origin/main":
    #!/usr/bin/env bash
    set -euo pipefail
    dir="$(dirname "$(git rev-parse --path-format=absolute --git-common-dir)")/.worktrees/deps-base"
    git fetch -q origin
    if [[ -d $dir ]]; then git -C "$dir" checkout -q --detach "{{base}}"; else git worktree add -q --detach "$dir" "{{base}}"; fi
    python3 scripts/depgraph diff "$dir" .

# Format, lint and test the desktop and mobile core crates
desktop-check:
    cargo fmt -p beep-controller -p beep-gpui -p beep-mobile-ffi --check
    cargo clippy -p beep-controller -p beep-gpui -p beep-mobile-ffi --all-targets --no-deps -- -D warnings
    # The phones build without the desktop feature, which the line above turns on.
    cargo check -p beep-mobile-ffi
    cargo test -p beep-controller -p beep-mobile-ffi

# Run the headless native GPUI desktop startup and rendering smoke check
desktop-smoke:
    cargo run -p beep-gpui -- --bench

# Build beep-mobile-ffi, generate the Xcode project, and compile the native SwiftUI iOS app for simulator
ios-build:
    bash scripts/ios-ffi.sh
    cd apps/ios && xcodegen generate
    xcodebuild -project apps/ios/Beep.xcodeproj -scheme Beep -configuration Debug -sdk iphonesimulator -derivedDataPath target/ios-sim CODE_SIGNING_ALLOWED=NO build

# Build, install and launch the native iOS app on an iOS simulator
ios-sim-run sim="iPhone 16":
    just ios-build
    xcrun simctl boot "{{sim}}" 2>/dev/null || true
    xcrun simctl install "{{sim}}" target/ios-sim/Build/Products/Debug-iphonesimulator/Beep.app
    xcrun simctl launch "{{sim}}" com.flashmind.beep

# Archive the native iOS app for device installation
ios-ipa:
    bash scripts/ios-ffi.sh
    cd apps/ios && xcodegen generate
    xcodebuild -project apps/ios/Beep.xcodeproj -scheme Beep -configuration Release -sdk iphoneos -archivePath target/ios/Beep.xcarchive archive

# Install the last built iOS app archive on a connected iPhone and open it. Optional device name.
[positional-arguments]
ios-install device="":
    #!/usr/bin/env bash
    set -euo pipefail
    app="target/ios/Beep.xcarchive/Products/Applications/Beep.app"
    [[ -d $app ]] || { echo "No iOS archive yet: run just ios-ipa" >&2; exit 1; }
    device="$1"
    if [[ -z $device ]]; then
        list=$(mktemp)
        xcrun devicectl list devices --json-output "$list" > /dev/null
        device=$(python3 -c 'import json,sys; ds=[d for d in json.load(open(sys.argv[1]))["result"]["devices"] if d.get("hardwareProperties",{}).get("platform")=="iOS" and d.get("hardwareProperties",{}).get("reality")=="physical"]; print(ds[0]["identifier"] if len(ds)==1 else "")' "$list")
        rm -f "$list"
    fi
    [[ -n $device ]] || { echo "Connect and unlock an iPhone, or pass its name" >&2; exit 1; }
    xcrun devicectl device install app --device "$device" "$app"
    xcrun devicectl device process launch --device "$device" com.flashmind.beep

# Build, install and launch the native iOS app on a connected iPhone. Optional device name.
[positional-arguments]
ios-run device="":
    just ios-ipa
    just ios-install "$1"

# Build beep-mobile-ffi JNI libraries and assemble the native Jetpack Compose debug APK
android-build:
    bash scripts/android-ffi.sh
    cd apps/android && ./gradlew assembleDebug

# Build, install and launch the native Android app on a connected Android device or emulator
android-run:
    just android-build
    adb install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
    adb shell am start -n com.flashmind.beep/.MainActivity

# Restart the server (kill old, start new)
restart-server:
    -pkill -f "beep-server {{server_config}}"
    @sleep 1
    bash -c 'target/debug/beep-server {{server_config}} > .dev/server.log 2>&1 & disown'
    @sleep 2
    @pgrep -f "beep-server {{server_config}}" > /dev/null && echo "Server started" || (echo "Server failed to start, check .dev/server.log"; exit 1)

# Stop the local server
stop-server:
    -pkill -f "beep-server {{server_config}}"

# End-to-end tests on Boat VMs: `just e2e` runs every scenario, `just e2e
# sync` one. It makes the VMs, runs, and deletes them (see tests/e2e/README.md).
e2e scenario="all" action="run":
    tests/e2e/e2e.sh {{scenario}} {{action}}

# Problem reports in R2, newest first: just reports
reports:
    uv run -q --with boto3 python -I scripts/reports.py --config {{server_config}} list

# Download and unzip a report to target/reports/<id>: just report R-ABC...
report id:
    uv run -q --with boto3 python -I scripts/reports.py --config {{server_config}} get {{id}}

# Delete a solved report's zip and manifest: just report-solved R-ABC...
report-solved id:
    uv run -q --with boto3 python -I scripts/reports.py --config {{server_config}} solved {{id}}

# Tail server logs
logs:
    tail -f .dev/server.log

# Tail device logcat for Beep
logcat:
    adb logcat -s beep,BeepApplication,MainActivity --format=brief
