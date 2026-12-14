# The Codex agent image for `runtime = "docker"` jobs (design 14): the `codex` CLI at a pinned version, git
# and the everyday tools a coding agent uses. Build it with `scripts/build-cli-image.sh codex`, which tags it
# `harness-useful-cli-codex:<CODEX_VERSION>`; a squad role then names that tag as its `image`.
#
# The runner starts the container as its own uid:gid with an empty HOME, so everything here must work for any user:
# the CLI is world-readable, and the entrypoint gives an unknown uid a passwd line.

# Match rust-toolchain.toml. Copy the native toolchain without per-user rustup proxies.
FROM rust:1.98.0-slim-trixie@sha256:17d1ba895198f9934c6314ec5346a0d5115372f3243390c3d731e242f35c2f27 AS rust
RUN rustup component add clippy rustfmt && mv "$(rustc --print sysroot)" /opt/rust

# node 24 on Debian trixie (git 2.47), pinned by digest.
FROM node:24-trixie-slim@sha256:dba4ec110a0d6a2f5c030319586a231e634325e344b80577e25f9cbf303aa6f7

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash ca-certificates coreutils curl findutils git grep jq less procps ripgrep sed \
    && apt-get clean \
    && find /var/lib/apt/lists -mindepth 1 -delete

# Shared, read-only browser binaries work with the runner's empty per-job HOME.
# /node_modules is the fallback for both ESM and CommonJS below any worktree.
ENV PLAYWRIGHT_BROWSERS_PATH=/opt/ms-playwright
RUN npm install -g bun@1.4.5 playwright@1.66.0 \
    && mkdir /node_modules \
    && ln -s "$(npm root -g)/playwright" /node_modules/playwright \
    && playwright install --with-deps chromium firefox \
    && ln -s "$(node -p "require('playwright').chromium.executablePath()")" /usr/local/bin/chromium \
    && ln -s "$(node -p "require('playwright').firefox.executablePath()")" /usr/local/bin/firefox \
    && chmod -R a+rX /opt/ms-playwright \
    && bun --version && chromium --version && firefox --version \
    && npm cache clean --force && apt-get clean \
    && find /var/lib/apt/lists -mindepth 1 -delete

# Compiler and linker for Rust crates with native dependencies. Cargo caches stay in the job HOME.
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential pkg-config libssl-dev cmake \
    && apt-get clean && find /var/lib/apt/lists -mindepth 1 -delete
COPY --from=rust /opt/rust /opt/rust
ENV PATH="/opt/rust/bin:${PATH}"
RUN cargo --version && rustc --version && cargo clippy --version && cargo fmt --version

ARG CODEX_VERSION=0.177.4

RUN npm install -g "@openai/codex@${CODEX_VERSION}" \
    && npm cache clean --force \
    && chmod -R a+rX "$(npm root -g)/@openai" \
    && codex --version

# Debian login shells reset PATH. Codex invokes bash -lc for agent commands.
RUN ln -s /opt/rust/bin/* /usr/local/bin/ && bash -lc 'cargo clippy --version'
LABEL io.harness-useful.rust-version="1.98.0"

# A uid the image does not know gets a passwd line from the entrypoint; the file is writable for that.
RUN chmod 0666 /etc/passwd

COPY --chmod=0755 entrypoint.sh /usr/local/bin/harness-entrypoint

ENV HOME=/home/agent

LABEL org.opencontainers.image.title="harness-useful-cli-codex" \
      org.opencontainers.image.description="Codex for harness-useful-kanban docker jobs" \
      org.opencontainers.image.source="https://github.com/MSpiechowicz/harness-useful-kanban" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      io.harness-useful.cli="codex" \
      io.harness-useful.cli-version="${CODEX_VERSION}"

ENTRYPOINT ["/usr/local/bin/harness-entrypoint"]
CMD ["codex", "--version"]
