#!/bin/sh
# Gives the runner's uid a passwd entry when the image does not know it (git and Node look the user up), then runs
# the command it was given.
set -eu

if ! id -un >/dev/null 2>&1; then
    printf 'agent:x:%s:%s:agent:%s:/bin/bash\n' "$(id -u)" "$(id -g)" "${HOME:-/home/agent}" >>/etc/passwd
fi

exec "$@"
