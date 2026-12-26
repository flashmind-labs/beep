#!/usr/bin/env bash
# Packages static Linux beep-companion binaries into tarballs, .deb, and .rpm installers:
#
#   bash scripts/package-companion-linux.sh <version> <binaries-dir> <output-dir>
#
# Expects <binaries-dir>/<target>/beep-companion for x86_64-unknown-linux-musl
# and aarch64-unknown-linux-musl.
set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "Usage: $0 <version> <binaries-dir> <output-dir>" >&2
    exit 1
fi

version="$1"
in_dir="$2"
out_dir="$3"

if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    echo "Invalid version '$version' (expected X.Y.Z)." >&2
    exit 1
fi

mkdir -p "$out_dir"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

build_deb() {
    local bin="$1"
    local deb_arch="$2"
    local stage="$tmp_dir/deb-$deb_arch"
    local size_kb

    mkdir -p "$stage/DEBIAN" "$stage/usr/bin"
    install -m 0755 "$bin" "$stage/usr/bin/beep-companion"
    size_kb="$(du -sk "$stage/usr" | cut -f1)"

    cat > "$stage/DEBIAN/control" <<EOF
Package: beep-companion
Version: $version
Section: devel
Priority: optional
Architecture: $deb_arch
Installed-Size: $size_kb
Maintainer: Flashmind Labs <support@flashmind.com>
Homepage: https://github.com/flashmind-labs/beep
Recommends: ca-certificates
Description: Companion CLI and stdio MCP server for joining a Beep mesh
 Join a Beep mesh as a paired companion peer to list and control Beep chats
 and coding agent sessions, run remote commands, manage projects, and expose
 a stdio MCP server (beep-companion mcp).
EOF

    dpkg-deb --root-owner-group --build "$stage" \
        "$out_dir/beep-companion_${version}_${deb_arch}.deb"
}

build_rpm() {
    local bin="$1"
    local rpm_arch="$2"
    local top="$tmp_dir/rpm-$rpm_arch"
    local spec="$top/SPECS/beep-companion.spec"

    mkdir -p "$top"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
    install -m 0755 "$bin" "$top/SOURCES/beep-companion"

    cat > "$spec" <<EOF
%define debug_package %{nil}
%define _build_id_links none
%global __strip /bin/true
%global __brp_strip %{nil}
%global __brp_strip_comment_note %{nil}
%global __brp_strip_static_archive %{nil}

Name:           beep-companion
Version:        $version
Release:        1
Summary:        Companion CLI and stdio MCP server for joining a Beep mesh
License:        MPL-2.0
URL:            https://github.com/flashmind-labs/beep
AutoReqProv:    no

%description
Join a Beep mesh as a paired companion peer to list and control Beep chats
and coding agent sessions, run remote commands, manage projects, and expose
a stdio MCP server (beep-companion mcp).

%install
install -D -m 0755 %{_sourcedir}/beep-companion %{buildroot}/usr/bin/beep-companion

%files
%attr(0755,root,root) /usr/bin/beep-companion
EOF

    rpmbuild -bb --quiet \
        --target "${rpm_arch}-linux" \
        --define "_topdir $top" \
        "$spec"

    local built="$top/RPMS/$rpm_arch/beep-companion-${version}-1.${rpm_arch}.rpm"
    if [[ ! -f "$built" ]]; then
        echo "Expected RPM not found: $built" >&2
        exit 1
    fi
    cp "$built" "$out_dir/"
}

package_target() {
    local target="$1"
    local deb_arch="$2"
    local rpm_arch="$3"
    local bin="$in_dir/$target/beep-companion"

    if [[ ! -f "$bin" ]]; then
        echo "Missing binary: $bin" >&2
        exit 1
    fi

    tar -czf "$out_dir/beep-companion-${version}-${target}.tar.gz" \
        -C "$in_dir/$target" beep-companion
    build_deb "$bin" "$deb_arch"
    build_rpm "$bin" "$rpm_arch"
}

package_target "x86_64-unknown-linux-musl" "amd64" "x86_64"
package_target "aarch64-unknown-linux-musl" "arm64" "aarch64"
