# syntax=docker/dockerfile:1
FROM rust:1.99-slim-trixie AS source
WORKDIR /src
COPY . .

# CI runs this stage before building the image.
FROM source AS check
RUN rustup component add rustfmt clippy
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo fmt --all --check \
    && cargo clippy -p beep-server -p beep-proto --all-targets -- -D warnings \
    && cargo test -p beep-server -p beep-proto

FROM source AS build
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --package beep-server --bin beep-server \
    && cp target/release/beep-server /usr/local/bin/

# Shared Linux musl cross-builder (x86_64 and aarch64) with zig.
FROM rust:1.99-slim-trixie AS linux-musl-builder
RUN apt-get update \
    && apt-get install -y --no-install-recommends python3-pip \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --no-cache-dir --break-system-packages ziglang==0.15.2 cargo-zigbuild==0.23.4 \
    && rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
WORKDIR /src
COPY . .

# The static beep-node release binaries for Linux, cross-built with zig:
# `docker build --target node-dist --output type=local,dest=<dir> .` writes
# <dir>/<target>/beep-node. The node workflow runs it.
FROM linux-musl-builder AS node-dist-build
ARG BEEP_SERVER_URL
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do \
        cargo zigbuild --release --locked --package beep-node --bin beep-node --target "$target" \
        && mkdir -p "/dist/$target" \
        && cp "target/$target/release/beep-node" "/dist/$target/" || exit 1; \
    done

# The static beep-companion release binaries for Linux, cross-built with zig:
# `docker build --target companion-dist --output type=local,dest=<dir> .` writes
# <dir>/<target>/beep-companion. The companion workflow runs it.
FROM linux-musl-builder AS companion-dist-build
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do \
        cargo zigbuild --release --locked --package beep-sdk --bin beep-companion --target "$target" \
        && mkdir -p "/dist/$target" \
        && cp "target/$target/release/beep-companion" "/dist/$target/" || exit 1; \
    done

# Shared Windows MSVC cross-builder with cargo-xwin.
FROM rust:1.99-slim-trixie AS windows-msvc-builder
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang lld llvm python3-pip \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --no-cache-dir --break-system-packages cargo-xwin==0.23.1 \
    && rustup target add x86_64-pc-windows-msvc
WORKDIR /src
COPY . .

# The Windows beep-node build, cross-compiled with cargo-xwin against the MSVC CRT it
# downloads. `--target node-dist-windows` writes
# <dir>/x86_64-pc-windows-msvc/beep-node.exe.
FROM windows-msvc-builder AS node-dist-windows-build
ARG BEEP_SERVER_URL
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    --mount=type=cache,target=/root/.cache/cargo-xwin,sharing=locked \
    cargo xwin build --release --locked --package beep-node --bin beep-node --target x86_64-pc-windows-msvc \
    && mkdir -p /dist/x86_64-pc-windows-msvc \
    && cp target/x86_64-pc-windows-msvc/release/beep-node.exe /dist/x86_64-pc-windows-msvc/

# The Windows beep-companion build, cross-compiled with cargo-xwin.
# `--target companion-dist-windows` writes
# <dir>/x86_64-pc-windows-msvc/beep-companion.exe.
FROM windows-msvc-builder AS companion-dist-windows-build
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    --mount=type=cache,target=/root/.cache/cargo-xwin,sharing=locked \
    cargo xwin build --release --locked --package beep-sdk --bin beep-companion --target x86_64-pc-windows-msvc \
    && mkdir -p /dist/x86_64-pc-windows-msvc \
    && cp target/x86_64-pc-windows-msvc/release/beep-companion.exe /dist/x86_64-pc-windows-msvc/

FROM scratch AS node-dist
COPY --from=node-dist-build /dist /

FROM scratch AS node-dist-windows
COPY --from=node-dist-windows-build /dist /

FROM scratch AS companion-dist
COPY --from=companion-dist-build /dist /

FROM scratch AS companion-dist-windows
COPY --from=companion-dist-windows-build /dist /

# Packages the static Linux beep-companion binaries into tarballs, .deb, and .rpm
# installers. Pass `--build-context companion-dist=<dir>` to reuse prebuilt binaries.
FROM debian:trixie-slim AS companion-packages-build
ARG VERSION
RUN apt-get update \
    && apt-get install -y --no-install-recommends rpm \
    && rm -rf /var/lib/apt/lists/*
COPY scripts/package-companion-linux.sh /usr/local/bin/package-companion-linux.sh
RUN --mount=from=companion-dist,target=/in \
    bash /usr/local/bin/package-companion-linux.sh "$VERSION" /in /out

FROM scratch AS companion-packages
COPY --from=companion-packages-build /out /

# The beep-node container image: the static binary, git, a shell, CA
# certificates and curl (the node fetches gh and its tools with it), running as uid 1000 with its state in /data. Its files are
# put together on the build machine for either architecture, so no emulation
# is needed: `docker build --platform linux/arm64 --target node-image .`.
# The node workflow hands in the binaries it built with
# `--build-context node-dist=<dir>` instead of compiling them again.
FROM --platform=$BUILDPLATFORM alpine:3.22 AS node-image-root
ARG TARGETARCH
RUN --mount=from=node-dist,target=/dist set -eu; \
    case "$TARGETARCH" in \
        amd64) arch=x86_64 ;; \
        arm64) arch=aarch64 ;; \
        *) echo "There is no beep-node for $TARGETARCH." >&2; exit 1 ;; \
    esac; \
    apk add --root /out --initdb --arch "$arch" --no-scripts --no-cache \
        --keys-dir "/usr/share/apk/keys/$arch" --repositories-file /etc/apk/repositories \
        alpine-baselayout busybox ca-certificates-bundle curl git; \
    # --no-scripts skips the busybox links, which this one's list matches.
    for applet in $(busybox --list-full); do \
        [ -e "/out/$applet" ] || ln -s /bin/busybox "/out/$applet"; \
    done; \
    echo 'beep:x:1000:1000:beep:/data:/bin/sh' >> /out/etc/passwd; \
    echo 'beep:x:1000:' >> /out/etc/group; \
    mkdir -p /out/data /out/usr/local/bin; \
    chown 1000:1000 /out/data; \
    install -m 0755 "/dist/$arch-unknown-linux-musl/beep-node" /out/usr/local/bin/beep-node
COPY deploy/node-entrypoint.sh /out/usr/local/bin/beep-node-entrypoint

FROM scratch AS node-image
COPY --from=node-image-root /out /
ENV PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/data
USER 1000:1000
WORKDIR /data
VOLUME /data
EXPOSE 47120/udp
ENTRYPOINT ["beep-node-entrypoint"]

# The pages `beep-web` serves. `--target web-dist --output type=local,dest=<dir> .` writes
# them to <dir>. They are the same for every architecture.
FROM --platform=$BUILDPLATFORM node:24-trixie-slim AS web-dist-build
WORKDIR /src/apps/desktop
COPY apps/desktop/package.json apps/desktop/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm,sharing=locked \
    npm ci --no-audit --no-fund
COPY apps/diagrams /src/apps/diagrams
COPY plugins/examples /src/plugins/examples
COPY apps/desktop/build.mjs apps/desktop/build-plugins.mjs apps/desktop/tsconfig.json ./
COPY apps/desktop/ghostty ghostty
COPY apps/desktop/dist dist
COPY apps/desktop/src-tauri/icons src-tauri/icons
COPY apps/desktop/src src
RUN npm run build

FROM scratch AS web-dist
COPY --from=web-dist-build /src/apps/desktop/dist /

# `beep-web` for the target architecture, cross-compiled on the build machine. It copies only
# what cargo reads, so a change elsewhere does not build it again. JOBS limits cargo.
FROM --platform=$BUILDPLATFORM rust:1.99-slim-trixie AS web-build
ARG TARGETARCH
ARG BUILDARCH
RUN set -eu; \
    case "$TARGETARCH" in \
        amd64) triple=x86_64-unknown-linux-gnu; cross=x86-64; libc=amd64 ;; \
        arm64) triple=aarch64-unknown-linux-gnu; cross=aarch64; libc=arm64 ;; \
        *) echo "There is no beep-web for $TARGETARCH." >&2; exit 1 ;; \
    esac; \
    echo "export TRIPLE=$triple" >/cross.env; \
    packages="g++ cmake ninja-build"; \
    if [ "$TARGETARCH" != "$BUILDARCH" ]; then \
        gnu="${triple%%-*}-linux-gnu"; \
        packages="$packages gcc-$cross-linux-gnu g++-$cross-linux-gnu libc6-dev-$libc-cross"; \
        rustup target add "$triple"; \
        upper=$(echo "$triple" | tr 'a-z-' 'A-Z_'); \
        lower=$(echo "$triple" | tr '-' '_'); \
        echo "export CARGO_TARGET_${upper}_LINKER=$gnu-gcc CC_${lower}=$gnu-gcc CXX_${lower}=$gnu-g++" >>/cross.env; \
    fi; \
    apt-get update; \
    apt-get install -y --no-install-recommends $packages; \
    rm -rf /var/lib/apt/lists/*
# The image must run on CPUs older than the build machine's, so ggml is not built for this one.
# On x86 it takes AVX and F16C and nothing newer (no AVX2, FMA or BMI2), as transcribe.cpp's own
# macOS builds do. On ARM these say nothing and it takes plain ARMv8.
ENV CMAKE_GENERATOR=Ninja TRANSCRIBE_CMAKE_ARGS="-DGGML_NATIVE=OFF -DGGML_SSE42=ON -DGGML_AVX=ON -DGGML_F16C=ON -DGGML_AVX2=OFF -DGGML_FMA=OFF -DGGML_BMI2=OFF -DGGML_AVX512=OFF"
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY patches patches
COPY crates crates
COPY apps/desktop/src-tauri apps/desktop/src-tauri
COPY plugins plugins
ARG JOBS
# The package alone, in a target folder no test build shares.
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=beep-web-target-$TARGETARCH,target=/src/target,sharing=locked \
    . /cross.env \
    && cargo build --release --locked --package beep-web --target "$TRIPLE" ${JOBS:+--jobs "$JOBS"} \
    && cp "target/$TRIPLE/release/beep-web" /usr/local/bin/

# Node.js for the target architecture: the agents' adapters need it.
FROM node:24-trixie-slim AS web-node

# `beep-web` in a container: a device of the mesh with its state, its projects and the agents it
# installs in the /data volume. It runs as uid 1000 with a read-only root file system. See
# deploy/web.
FROM debian:trixie-slim AS web-image
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl git less openssh-client procps ripgrep tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 1000 --user-group --no-create-home --home-dir /data/home --shell /bin/bash beep \
    # A login shell sets PATH anew: put what is installed on the volume back, after the system's.
    && echo 'PATH="$PATH:$HOME/.local/bin:$HOME/.npm-global/bin"' >/etc/profile.d/beep.sh \
    # A new named volume takes these folders and their owner from the image.
    && install -d -o beep -g beep /data /data/beep /data/projects /data/home \
        /data/home/.local /data/home/.local/bin
COPY --from=web-node /usr/local/bin/node /opt/node/bin/node
COPY --from=web-node /usr/local/lib/node_modules/npm /opt/node/lib/node_modules/npm
COPY --from=web-node /usr/local/LICENSE /opt/node/LICENSE
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /opt/node/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /opt/node/bin/npx \
    && ln -s /opt/node/bin/node /opt/node/bin/npm /opt/node/bin/npx /usr/local/bin/ \
    && npm --version
COPY --from=web-build /usr/local/bin/beep-web /usr/local/bin/
COPY --from=web-dist / /usr/share/beep-web/
COPY --chmod=755 deploy/web/entrypoint.sh /usr/local/bin/beep-web-entrypoint
# The volume's folders come last: what an agent puts there does not stand in for a program the
# container runs itself.
ENV HOME=/data/home \
    XDG_CONFIG_HOME=/data/home/.config \
    XDG_DATA_HOME=/data/home/.local/share \
    XDG_STATE_HOME=/data/home/.local/state \
    XDG_CACHE_HOME=/data/home/.cache \
    NPM_CONFIG_PREFIX=/data/home/.npm-global \
    PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/data/home/.local/bin:/data/home/.npm-global/bin \
    LANG=C.UTF-8 \
    BEEP_WEB_DATA=/data/beep \
    BEEP_WEB_PROJECTS=/data/projects \
    BEEP_WEB_ASSETS=/usr/share/beep-web \
    BEEP_WEB_LISTEN=0.0.0.0:47130
USER 1000:1000
WORKDIR /data
VOLUME /data
EXPOSE 47130
STOPSIGNAL SIGTERM
# The one request that needs no login, which the server does not log.
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --start-interval=1s \
    CMD /usr/bin/curl -q --noproxy '*' -fsS -o /dev/null "http://127.0.0.1:${BEEP_WEB_LISTEN##*:}/api/login"
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/beep-web-entrypoint"]

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home beep \
    && mkdir /data && chown beep:beep /data
COPY --from=build /usr/local/bin/beep-server /usr/local/bin/
COPY deploy/entrypoint.sh /usr/local/bin/beep-entrypoint
# Starts as root, then runs the server as beep with no capabilities.
WORKDIR /data
ENTRYPOINT ["beep-entrypoint"]
CMD ["/data/config.toml"]
