# The Codex agent image for `runtime = "docker"` jobs (design 14): the `codex` CLI at a pinned version, git
# and the everyday tools a coding agent uses. Build it with `scripts/build-cli-image.sh codex`, which tags it
# `harness-useful-cli-codex:<CODEX_VERSION>`; a squad role then names that tag as its `image`.
#
# The runner starts the container as its own uid:gid with an empty HOME, so everything here must work for any user:
# the CLI is world-readable, and the entrypoint gives an unknown uid a passwd line.

# node 24 on Debian trixie (git 2.47), pinned by digest.
FROM node:24-trixie-slim@sha256:dba4ec110a0d6a2f5c030319586a231e634325e344b80577e25f9cbf303aa6f7

ARG CODEX_VERSION=0.177.4

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash ca-certificates coreutils curl findutils git grep jq less procps ripgrep sed \
    && apt-get clean \
    && find /var/lib/apt/lists -mindepth 1 -delete

RUN npm install -g "@openai/codex@${CODEX_VERSION}" \
    && npm cache clean --force \
    && chmod -R a+rX "$(npm root -g)/@openai" \
    && codex --version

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
