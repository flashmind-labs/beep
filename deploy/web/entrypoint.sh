#!/bin/sh
# Readies the volume for beep-web, then runs it. Under tini, as the image's user.
set -eu

for folder in "$HOME/.local/bin" "$BEEP_WEB_DATA" "$BEEP_WEB_PROJECTS"; do
    if ! mkdir -p "$folder" 2>/dev/null || [ ! -w "$folder" ]; then
        echo "beep-web cannot write $folder: the /data volume must belong to user $(id -u). For a folder of the host mounted there, run on the host: sudo chown -R $(id -u):$(id -g) <folder>" >&2
        exit 1
    fi
done

# The node installs a Node.js of its own for the agents' adapters, unless it finds one in its
# folder: give it the image's.
adapters=$BEEP_WEB_DATA/node/agent-adapters
if [ ! -e "$adapters/node" ] && [ ! -L "$adapters/node" ]; then
    mkdir -p "$adapters"
    ln -s /opt/node "$adapters/node"
fi

exec /usr/local/bin/beep-web "$@"
