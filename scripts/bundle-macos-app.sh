#!/usr/bin/env bash
# Assemble Beep.app on macOS from a compiled beep-gpui binary.
set -euo pipefail

sparkle=0
if [[ "${1:-}" == "--sparkle" ]]; then
    sparkle=1
    shift
fi

if [[ $# != 2 ]]; then
    echo 'Usage: bash scripts/bundle-macos-app.sh [--sparkle] <beep-gpui-binary> <Beep.app>' >&2
    exit 1
fi

binary="$1"
app="$2"
root="$(cd "$(dirname "$0")/.." && pwd)"

[[ -f "$binary" ]] || { echo "Missing binary: $binary" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/apps/gpui/Cargo.toml" | head -1)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version in apps/gpui/Cargo.toml" >&2; exit 1; }

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$binary" "$app/Contents/MacOS/beep-gpui"
cp "$root/apps/gpui/assets/icons/icon.icns" "$app/Contents/Resources/icon.icns"

cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDisplayName</key>
	<string>Beep</string>
	<key>CFBundleExecutable</key>
	<string>beep-gpui</string>
	<key>CFBundleIconFile</key>
	<string>icon.icns</string>
	<key>CFBundleIdentifier</key>
	<string>com.flashmind.beep.desktop</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>Beep</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>${version}</string>
	<key>CFBundleVersion</key>
	<string>${version}</string>
	<key>LSMinimumSystemVersion</key>
	<string>13.0</string>
	<key>LSUIElement</key>
	<true/>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSMicrophoneUsageDescription</key>
	<string>Dictate prompts with your voice</string>
	<key>NSQuitAlwaysKeepsWindows</key>
	<false/>
	<key>SUAutomaticallyUpdate</key>
	<false/>
	<key>SUEnableAutomaticChecks</key>
	<true/>
	<key>SUFeedURL</key>
	<string>https://releases.flashmind.com/beep/macos/appcast-minor.xml</string>
	<key>SUPublicEDKey</key>
	<string>FngKNNWKoL668elFXKs0q5FISZkd353iGdLZt3Q42to=</string>
	<key>SUScheduledCheckInterval</key>
	<integer>3600</integer>
</dict>
</plist>
EOF

if [[ "$sparkle" == 1 ]]; then
    framework="$root/target/sparkle/Sparkle.framework"
    [[ -d "$framework" ]] || { echo "Missing Sparkle.framework at $framework" >&2; exit 1; }
    mkdir -p "$app/Contents/Frameworks"
    cp -R "$framework" "$app/Contents/Frameworks/Sparkle.framework"
    install_name_tool -add_rpath "@executable_path/../Frameworks" "$app/Contents/MacOS/beep-gpui" 2>/dev/null || true
fi

if [[ -n "${APPLE_SIGNING_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp \
        --entitlements "$root/scripts/installer/Entitlements.plist" \
        --sign "$APPLE_SIGNING_IDENTITY" "$app"
fi
