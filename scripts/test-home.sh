#!/bin/sh
# Makes ~/.cache/beep-tests/<checkout> and points the tests at it: nothing they start reads
# or writes the user's files, and a node they run knows it is under test
# (`under_test` in crates/node/src/lib.rs). Prints the variables, or hands them
# to nextest when it runs this as a setup script.
set -eu

# Not in the checkout: Git would take a project a test makes there for part of it.
home="$HOME/.cache/beep-tests/$(basename "$(cd "$(dirname "$0")/.." && pwd)")"
mkdir -p "$home"
# Without it zsh asks its first-run questions in every test terminal.
: > "$home/.zshrc"
printf '[user]\n\tname = Test\n\temail = test@example.com\n' > "$home/.gitconfig"
# The Git LFS tests skip themselves without its filter.
if command -v git-lfs > /dev/null; then HOME="$home" XDG_CONFIG_HOME= git lfs install --skip-repo > /dev/null; fi

# Empty XDG folders are those under HOME, also for a test that sets a HOME of its own.
cat >> "${NEXTEST_ENV:-/dev/stdout}" <<EOF
CARGO_HOME=${CARGO_HOME:-$HOME/.cargo}
RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup}
HOME=$home
XDG_CONFIG_HOME=
XDG_CACHE_HOME=
XDG_DATA_HOME=
XDG_STATE_HOME=
BEEP_NODE_TEST=1
EOF
