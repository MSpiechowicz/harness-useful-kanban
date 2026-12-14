#!/bin/sh
# Refresh both local job images and record successful upgrades in the Dockerfiles.
set -eu

root="$(cd "$(dirname "$0")/.." && pwd)"
docker="${DOCKER:-docker}"
cache="$(mktemp -d)"
trap 'rm -rf "$cache"' EXIT

update_image() {
    cli=$1
    package=$2
    arg=$3
    context="$root/images/cli-$cli"
    file="$context/Dockerfile"
    image="harness-useful-cli-$cli"
    pinned=$(sed -n "s/^ARG $arg=//p" "$file")
    version=$(npm view "$package" dist-tags.latest --cache "$cache" --prefer-online)
    for value in "$pinned" "$version"; do
        if [ "$(printf '%s' "$value" | wc -l)" -ne 0 ] ||
            ! printf '%s\n' "$value" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$'; then
            echo "$cli: invalid Dockerfile pin or npm version" >&2
            exit 1
        fi
    done
    if [ "$(printf '%s\n' "$pinned" "$version" | sort -V | head -1)" != "$pinned" ]; then
        echo "$cli: refusing downgrade from $pinned to $version" >&2
        exit 1
    fi

    id=$("$docker" image inspect --format '{{.Id}}' "$image:$version" 2>/dev/null || true)
    latest=$("$docker" image inspect --format '{{.Id}}' "$image:latest" 2>/dev/null || true)
    # A CLI tag can predate the development tools even if its CLI version is current.
    rust=$(sed -n 's/^FROM rust:\([0-9.]*\)-.*/\1/p' "$file")
    if [ -z "$id" ] || [ "$version" != "$pinned" ] ||
        [ "$("$docker" image inspect --format '{{index .Config.Labels "io.harness-useful.rust-version"}}' "$id")" != "$rust" ] ||
        ! "$docker" image inspect --format '{{range .Config.Env}}{{println .}}{{end}}' "$id" |
            grep -q '^PLAYWRIGHT_BROWSERS_PATH='; then
        echo "Building $image:$version"
        "$docker" build --build-arg "$arg=$version" --iidfile "$cache/$cli.id" "$context"
        id=$(cat "$cache/$cli.id")
    elif [ "$id" = "$latest" ]; then
        echo "$cli $version is current"
        return
    fi

    # Both images default to running their CLI with --version.
    actual=$("$docker" run --rm "$id")
    case " $actual " in
        *" $version "*) ;;
        *) echo "$cli: expected $version, got $actual" >&2; exit 1 ;;
    esac
    "$docker" tag "$id" "$image:$version"
    "$docker" tag "$id" "$image:latest"
    if [ "$version" != "$pinned" ]; then
        sed -i "s/^ARG $arg=.*/ARG $arg=$version/" "$file"
    fi
    echo "Updated $image:latest to $version"
}

update_image codex @openai/codex CODEX_VERSION
update_image claude @anthropic-ai/claude-code CLAUDE_CODE_VERSION
