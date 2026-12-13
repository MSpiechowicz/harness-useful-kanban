#!/bin/sh
# Builds a CLI image for `runtime = "docker"` jobs: `scripts/build-cli-image.sh [claude|codex]`.
# The tag is `harness-useful-cli-<cli>:<version>`, the version read from the Dockerfile's pinned ARG, and the image
# is also tagged `:latest`. DOCKER (default `docker`) names the program.
set -eu

cli="${1:-claude}"
root="$(cd "$(dirname "$0")/.." && pwd)"
context="$root/images/cli-$cli"
docker="${DOCKER:-docker}"

if [ ! -f "$context/Dockerfile" ]; then
    echo "no image for '$cli' (looked for $context/Dockerfile)" >&2
    exit 2
fi

version="$(sed -n 's/^ARG [A-Z_]*_VERSION=\(.*\)$/\1/p' "$context/Dockerfile" | head -n 1)"

if [ -z "$version" ]; then
    echo "cannot read the pinned version from $context/Dockerfile" >&2
    exit 1
fi

image="harness-useful-cli-$cli"

"$docker" build --tag "$image:$version" --tag "$image:latest" "$context"

echo "built $image:$version"
