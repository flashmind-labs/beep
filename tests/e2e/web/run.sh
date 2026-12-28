#!/usr/bin/env bash
# End to end on the local Docker: the web service of deploy/web/compose.yaml, its Caddy with a
# certificate of its own, and two beep-node containers in one mesh. It makes its own images, network and volumes, all named after this run,
# and removes exactly those, on failure too. The containers reach each other through iroh, which
# needs the internet for discovery. It needs `npm ci` in apps/desktop, Playwright's Chromium and
# WebKit, and musl-gcc.
#
#   tests/e2e/web/run.sh
#
# E2E_WEB_IMAGE, E2E_NODE_IMAGE: use these images instead of building them.
# E2E_KEEP=1: leave everything running, to look at it. Remove it with the labels this prints.
set -euo pipefail

root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
run=beep-e2e-web-$(date +%y%m%d%H%M%S)-$$
logs=$root/tests/e2e/.logs/web
mkdir -p "$HOME/.cache/tmp"
scratch=$(mktemp -d "$HOME/.cache/tmp/e2e-web.XXXXXX")
built=()

compose() {
    docker compose --project-name "$run" -f "$root/deploy/web/compose.yaml" -f "$scratch/override.yaml" "$@"
}

cleanup() {
    status=$?
    trap - EXIT
    set +e
    containers=$(docker ps -aq --filter "label=beep.run=$run")

    # The page's traces and what it showed.
    if [ "$status" -ne 0 ] && [ -d "$scratch/playwright" ]; then
        mkdir -p "$logs"
        cp -R "$scratch/playwright" "$logs/"
    fi

    if [ "${E2E_KEEP:-}" = 1 ]; then
        echo "kept: containers, volumes and networks with label beep.run=$run, files in $scratch"
        exit "$status"
    fi

    if [ "$status" -ne 0 ] && [ -n "$containers" ]; then
        mkdir -p "$logs"
        for id in $containers; do
            name=$(docker inspect -f '{{.Name}}' "$id")
            docker logs "$id" >"$logs${name}.log" 2>&1
            echo "--- ${name#/} ---"
            tail -n 30 "$logs${name}.log"
        done
    fi

    echo "$containers" | xargs -r docker rm -fv >/dev/null
    docker volume ls -q --filter "label=beep.run=$run" | xargs -r docker volume rm >/dev/null
    docker network ls -q --filter "label=beep.run=$run" | xargs -r docker network rm >/dev/null
    for image in "${built[@]:-}"; do
        [ -n "$image" ] && docker rmi "$image" >/dev/null
    done
    rm -rf "$scratch"
    echo "exit $status after ${SECONDS}s"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

web_image=${E2E_WEB_IMAGE:-}
node_image=${E2E_NODE_IMAGE:-}

if [ -z "$web_image" ]; then
    web_image=beep-web:$run
    docker build --load --target web-image --build-arg JOBS="${E2E_JOBS:-8}" \
        --label beep.temp=true --label beep.e2e=web -t "$web_image" .
    built+=("$web_image")
fi

if [ -z "$node_image" ]; then
    node_image=beep-node:$run
    target=x86_64-unknown-linux-musl
    cargo build -j "${E2E_JOBS:-8}" --release --locked -p beep-node --target "$target"
    mkdir -p "$scratch/node-dist/$target"
    cp "${CARGO_TARGET_DIR:-$root/target}/$target/release/beep-node" "$scratch/node-dist/$target/"
    docker build --load --platform linux/amd64 --target node-image \
        --build-context "node-dist=$scratch/node-dist" \
        --label beep.temp=true --label beep.e2e=web -t "$node_image" .
    built+=("$node_image")
fi

# A test build of the app binds the address this names, so a release must not know the name.
docker run --rm --label "beep.run=$run" --entrypoint cat "$web_image" /usr/local/bin/beep-web >"$scratch/beep-web"
if grep -aq BEEP_TEST_BIND "$scratch/beep-web"; then
    echo "BEEP_TEST_BIND is in the binary" >&2
    exit 1
fi
rm "$scratch/beep-web"

free_port() {
    node -e 'const s = require("net").createServer().listen(0, "127.0.0.1", () => { console.log(s.address().port); s.close(); })'
}
port=$(free_port)
# Caddy listens on the port its address names, so it is the same inside and out.
https_port=$(free_port)
cat >"$scratch/override.yaml" <<YAML
services:
  beep:
    image: $web_image
    pull_policy: never
    labels: &labels
      beep.run: $run
      beep.temp: "true"
      beep.e2e: web
    environment:
      BEEP_WEB_NAME: web-box
  set-BEEP_WEB_URL-in-env:
    labels: *labels
  caddy:
    labels: *labels
    ports: !override
      - "127.0.0.1:$https_port:$https_port"
volumes:
  beep:
    labels: *labels
  caddy-data:
    labels: *labels
  caddy-config:
    labels: *labels
networks:
  default:
    labels: *labels
YAML

# Over whatever a deploy/web/.env of this checkout says.
export BEEP_WEB_PORT=$port BEEP_WEB_URL=https://localhost:$https_port BEEP_WEB_NAME='' BEEP_WEB_ALLOW_HTTP=''
compose create --no-build beep
# A stand-in agent, on the volume before the first start.
docker cp "$root/tests/e2e/web/opencode" "$(compose ps -aq beep):/data/home/.local/bin/opencode"
compose start beep
compose --profile https up -d --no-build caddy

password=$(head -c 18 /dev/urandom | base64)
RUN=$run WEB_CONTAINER=$(compose ps -aq beep) WEB_PORT=$port NODE_IMAGE=$node_image PASSWORD=$password SCRATCH=$scratch \
    WEB_HTTPS=$BEEP_WEB_URL \
    node "$root/tests/e2e/web/e2e.mjs"

# The page itself, in both engines, on the mesh and the project the script left.
cd "$root/apps/desktop"
BEEP_WEB_REAL=http://127.0.0.1:$port BEEP_WEB_PASSWORD=$password \
    BEEP_WEB_PROJECT=local/demo BEEP_WEB_DEVICE=web-box \
    npx playwright test web-real --project=macOS --project=WebKit --workers=1 --output="$scratch/playwright"
