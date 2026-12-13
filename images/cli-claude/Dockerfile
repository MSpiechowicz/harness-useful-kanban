# The Claude Code agent image for `runtime = "docker"` jobs (design 14): the `claude` CLI at a pinned version, git
# and the everyday tools a coding agent uses. Build it with `scripts/build-cli-image.sh claude`, which tags it
# `harness-useful-cli-claude:<CLAUDE_CODE_VERSION>`; a squad role then names that tag as its `image`.
#
# The runner starts the container as its own uid:gid with an empty HOME, so everything here must work for any user:
# the CLI is world-readable, and the entrypoint gives an unknown uid a passwd line.

# node 24 on Debian trixie (git 2.47), pinned by digest.
FROM node:24-trixie-slim@sha256:dba4ec110a0d6a2f5c030319586a231e634325e344b80577e25f9cbf303aa6f7

ARG CLAUDE_CODE_VERSION=2.1.346

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash ca-certificates coreutils curl findutils git grep jq less procps ripgrep sed \
    && apt-get clean \
    && find /var/lib/apt/lists -mindepth 1 -delete

RUN npm install -g "@anthropic-ai/claude-code@${CLAUDE_CODE_VERSION}" \
    && npm cache clean --force \
    && chmod -R a+rX "$(npm root -g)/@anthropic-ai" \
    && claude --version

# A uid the image does not know gets a passwd line from the entrypoint; the file is writable for that.
RUN chmod 0666 /etc/passwd

COPY --chmod=0755 entrypoint.sh /usr/local/bin/harness-entrypoint

# The version is pinned; the CLI must not replace itself in a container that is thrown away anyway.
ENV DISABLE_AUTOUPDATER=1 \
    DISABLE_UPDATES=1 \
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 \
    HOME=/home/agent

LABEL org.opencontainers.image.title="harness-useful-cli-claude" \
      org.opencontainers.image.description="Claude Code for harness-useful-kanban docker jobs" \
      org.opencontainers.image.source="https://github.com/MSpiechowicz/harness-useful-kanban" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      io.harness-useful.cli="claude" \
      io.harness-useful.cli-version="${CLAUDE_CODE_VERSION}"

ENTRYPOINT ["/usr/local/bin/harness-entrypoint"]
CMD ["claude", "--version"]
