#!/bin/sh
# Use a login shell and an empty writable HOME like a non-root coding job.
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
version=$(sed -n 's/^channel = "\(.*\)"/\1/p' "$root/rust-toolchain.toml")
for cli in codex claude; do
    image="harness-useful-cli-$cli:latest"
    echo "Testing $image"
    "${DOCKER:-docker}" run --rm --init --network=none --cap-drop=ALL \
        --security-opt=no-new-privileges --user=12345:12345 \
        --tmpfs /home/agent:uid=12345,gid=12345 --workdir /tmp \
        --env "EXPECTED_RUST=$version" -i "$image" bash -le <<'CHECK'
rustc --version
test "$(rustc --version | cut -d ' ' -f 2)" = "$EXPECTED_RUST"
cargo --version
cargo new --offline --lib --vcs none smoke
cd smoke
cargo fmt --check
cargo clippy --offline --all-targets -- -D warnings
cargo test --offline --lib
CHECK
done
