#!/usr/bin/env bash
# Build beep-gpui on Linux and bundle Debian (.deb) and AppImage installers.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' apps/gpui/Cargo.toml | head -1)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid version in apps/gpui/Cargo.toml" >&2; exit 1; }

cargo build -p beep-gpui --release --locked

target_dir="${CARGO_TARGET_DIR:-$root/target}"
binary="$target_dir/release/beep-gpui"
[[ -f "$binary" ]] || { echo "Missing release binary: $binary" >&2; exit 1; }

bundle="$target_dir/release/bundle"
deb_dir="$bundle/deb"
appimage_dir="$bundle/appimage"
rm -rf "$bundle"
mkdir -p "$deb_dir" "$appimage_dir"

deb_root="$bundle/deb-root"
mkdir -p "$deb_root/DEBIAN" "$deb_root/usr/bin" \
    "$deb_root/usr/share/applications" \
    "$deb_root/usr/share/icons/hicolor/128x128/apps"
install -m 755 "$binary" "$deb_root/usr/bin/beep-gpui"
cp apps/gpui/assets/icons/128x128.png "$deb_root/usr/share/icons/hicolor/128x128/apps/beep.png"

cat > "$deb_root/usr/share/applications/beep.desktop" <<'EOF'
[Desktop Entry]
Name=Beep
Comment=Run coding agents across your machines
Exec=beep-gpui
Icon=beep
Terminal=false
Type=Application
Categories=Development;
StartupWMClass=beep-gpui
EOF

cat > "$deb_root/DEBIAN/control" <<EOF
Package: beep
Version: ${version}
Section: devel
Priority: optional
Architecture: amd64
Depends: libc6, libdbus-1-3, libwebkit2gtk-4.1-0
Maintainer: Flashmind <support@flashmind.com>
Description: Native GPUI desktop client for Beep
EOF

dpkg-deb --root-owner-group --build "$deb_root" "$deb_dir/Beep_${version}_amd64.deb"

appdir="$bundle/AppDir"
mkdir -p "$appdir/usr/bin"
install -m 755 "$binary" "$appdir/usr/bin/beep-gpui"
cp "$deb_root/usr/share/applications/beep.desktop" "$appdir/beep.desktop"
cp apps/gpui/assets/icons/128x128.png "$appdir/beep.png"
cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/beep-gpui" "$@"
EOF
chmod 755 "$appdir/AppRun"

tool="appimagetool"
if ! command -v "$tool" >/dev/null 2>&1; then
    tool="$bundle/appimagetool"
    log=$(mktemp)
    trap 'rm -f "$log"' EXIT
    url="https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
    for attempt in 1 2 3; do
        if curl --fail --silent --show-error --location "$url" -o "$tool" 2>"$log"; then
            chmod 755 "$tool"
            break
        fi
        cat "$log" >&2
        if [[ $attempt == 3 ]] || ! grep -Eq 'returned error: 5[0-9]{2}' "$log"; then
            exit 1
        fi
        echo "appimagetool download returned a server error; retrying ($attempt/3)." >&2
        sleep "$((attempt * 5))"
    done
fi

appimage="$appimage_dir/Beep_${version}_amd64.AppImage"
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$tool" "$appdir" "$appimage"

if [[ -n "${UPDATER_KEY_FILE:-}" && -f "${UPDATER_KEY_FILE}" ]]; then
    if [[ -n "${UPDATER_PASSWORD_FILE:-}" && -s "${UPDATER_PASSWORD_FILE}" ]]; then
        minisign -Sm "$appimage" -s "$UPDATER_KEY_FILE" -x "$appimage.sig" < "$UPDATER_PASSWORD_FILE"
    else
        printf '\n' | minisign -Sm "$appimage" -s "$UPDATER_KEY_FILE" -x "$appimage.sig"
    fi
fi
