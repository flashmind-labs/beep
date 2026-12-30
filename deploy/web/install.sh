#!/bin/sh
# Installs Beep web, or updates it, as a systemd service of this user:
#
#   curl -fsSL https://releases.flashmind.com/beep/web/install.sh | sh
#
# With Docker, use compose.yaml instead: see README.md.
#
# BEEP_WEB_VERSION picks a version instead of the latest one.
# BEEP_WEB_BASE replaces the download location, for testing.
set -eu

base=${BEEP_WEB_BASE:-https://releases.flashmind.com/beep/web}
root="$HOME/.local/share/beep-web"
unit="$HOME/.config/systemd/user/beep-web.service"
settings="$HOME/.config/beep-web/env"
tmp=""

say() { printf '%s\n' "$*"; }
fail() { printf 'beep-web install: %s\n' "$*" >&2; exit 1; }

cleanup() {
    if [ -n "$tmp" ]; then rm -rf "$tmp"; fi
}

fetch() { curl -fsSL --retry 3 -o "$2" "$1"; }

# Everything the service needs, before anything is changed.
check() {
    [ "$(uname -s)" = Linux ] || fail "Beep web runs on Linux. On a Mac or Windows, use the Beep desktop app"
    [ "$(id -u)" != 0 ] || fail "run this as a normal user: coding agents refuse to work as root. With Docker, use the container instead"

    for program in curl tar git sha256sum; do
        command -v "$program" > /dev/null 2>&1 || fail "needs $program"
    done

    if ldd --version 2>&1 | grep -qi musl; then
        fail "this system uses musl. Use the container instead"
    fi

    XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
    export XDG_RUNTIME_DIR
    systemctl --user show-environment > /dev/null 2>&1 ||
        fail "no systemd user service manager answers. Log in over SSH or at the machine (not with su or sudo), or use the container"
}

# The value of $1 in the settings file, or $2.
setting() {
    value=$(sed -n "s/^$1=//p" "$settings" 2> /dev/null | tail -n 1 | tr -d "\"'")
    printf '%s' "${value:-$2}"
}

# Prints the setup code once the service answers, while there is no password.
show_address() {
    port=$(setting BEEP_WEB_LISTEN 127.0.0.1:47130)
    port=${port##*:}
    address=$(setting BEEP_WEB_URL "http://localhost:$port")
    waited=0

    until state=$(curl -fsS --noproxy '*' "http://127.0.0.1:$port/api/login" 2> /dev/null); do
        waited=$((waited + 1))
        [ "$waited" -lt 60 ] || fail "installed, but it does not answer. See: journalctl --user -u beep-web"
        sleep 1
    done

    say ""
    say "Beep web runs on $address"

    case "$state" in
        *'"setup":true'*)
            code=$(journalctl --user -u beep-web -o cat --no-pager 2> /dev/null | sed -n 's/.*setup code: //p' | tail -n 1)
            if [ -n "$code" ]; then
                say "Setup code: $code"
            else
                say "Its log has the setup code: journalctl --user -u beep-web | grep 'setup code'"
            fi
            ;;
    esac
}

main() {
    check

    case $(uname -m) in
        x86_64 | amd64) target=x86_64-unknown-linux-gnu ;;
        aarch64 | arm64) target=aarch64-unknown-linux-gnu ;;
        *) fail "no build for $(uname -m)" ;;
    esac

    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM

    # Another server there would answer in the new one's place.
    listen=$(setting BEEP_WEB_LISTEN 127.0.0.1:47130)
    if ! systemctl --user is-active --quiet beep-web.service &&
        curl -sS --noproxy '*' -m 5 -o /dev/null "http://127.0.0.1:${listen##*:}" 2> /dev/null; then
        fail "port ${listen##*:} is taken, perhaps by Beep web in Docker. Put another in $settings, such as BEEP_WEB_LISTEN=127.0.0.1:47131, then run this again"
    fi

    mkdir -p "$root" "$HOME/.local/bin" "${unit%/*}" "${settings%/*}"
    # The data holds the key to the user's machines.
    chmod 700 "$root" "${settings%/*}"
    tmp=$(mktemp -d "$root/.install.XXXXXX")

    version=${BEEP_WEB_VERSION:-}

    if [ -z "$version" ]; then
        fetch "$base/latest.txt" "$tmp/latest.txt" || fail "could not read the latest version from $base"
        version=$(tr -d ' \t\r\n' < "$tmp/latest.txt")
    fi

    version=${version#v}
    case "$version" in
        "" | *[!0-9.]*) fail "bad version '$version'" ;;
    esac

    archive="beep-web-$version-$target.tar.gz"
    say "Downloading beep-web $version for $target"
    fetch "$base/$version/$archive" "$tmp/$archive" || fail "could not download $base/$version/$archive"
    fetch "$base/$version/SHA256SUMS" "$tmp/SHA256SUMS" || fail "could not download $base/$version/SHA256SUMS"
    expected=$(awk -v f="$archive" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
    [ -n "$expected" ] || fail "$archive is not listed in SHA256SUMS"
    actual=$(sha256sum "$tmp/$archive" | cut -d ' ' -f 1)
    [ "$actual" = "$expected" ] || fail "checksum mismatch for $archive (expected $expected, got $actual); nothing was installed"

    mkdir "$tmp/app"
    tar -xzf "$tmp/$archive" -C "$tmp/app"

    # The running server keeps the old program and pages until it restarts.
    if [ -d "$root/app" ]; then mv "$root/app" "$tmp/old"; fi
    mv "$tmp/app" "$root/app"
    ln -sfn "$root/app/beep-web" "$HOME/.local/bin/beep-web"
    mkdir -p "$root/data" "$root/projects" "$root/home/.local/bin"
    cp "$root/app/beep-web.service" "$unit"

    systemctl --user daemon-reload
    systemctl --user enable --quiet beep-web.service
    systemctl --user restart beep-web.service || fail "could not start. See: journalctl --user -u beep-web"

    user=$(id -un)
    if ! loginctl --no-ask-password enable-linger "$user" > /dev/null 2>&1; then
        say ""
        say "The service stops when you log out. To keep it running, run once:"
        say "  sudo loginctl enable-linger $user"
    fi

    show_address
}

main "$@"
