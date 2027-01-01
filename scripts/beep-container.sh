#!/bin/sh
# Run inside a Linux workspace without systemd, after installing beep-node and tmux.
# Launch from the container startup command on each boot. Pair only once.
set -eu
umask 077
case "${1:-start}" in
  --help|-h) echo "Usage: beep-container.sh [start|status|join]  (pass the pairing ticket on stdin for join)"; exit 0 ;;
esac
export PATH="$HOME/.local/bin:$PATH"
dir="${XDG_CONFIG_HOME:-$HOME/.config}/beep-node"
node="$(command -v beep-node)"
test -x "$node"
mkdir -p "$dir"
case "${1:-start}" in
  start)
    if ! tmux -L beep-node-service has-session -t '=beep' 2>/dev/null; then
      launcher="$(realpath "$0")"
      tmux -L beep-node-service new-session -d -s beep -c "$HOME" /bin/sh "$launcher" serve
    fi
    ;;
  serve)
    cd "$HOME"
    log="$dir/container.log"
    while :; do
      if [ -f "$log" ] && [ "$(wc -c < "$log")" -gt 10485760 ]; then mv -f "$log" "$log.1"; fi
      "$node" --dir "$dir" run </dev/null >>"$log" 2>&1 || :
      sleep 2
    done
    ;;
  join) exec "$node" --dir "$dir" mesh join - ;;
  status) exec "$node" --dir "$dir" status ;;
  *) exit 2 ;;
esac
