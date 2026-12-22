#!/usr/bin/env bash
# Build the host and run it on this machine, for development.
#
#   scripts/run.sh               build and run it at http://localhost:7363
#   scripts/run.sh <command>     build and run one command, such as: config check
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

HOST_COMMIT="$( git rev-parse --short HEAD 2>/dev/null || echo unknown )"
export HOST_COMMIT
cargo build --locked --quiet

if [ $# -gt 0 ]; then
	exec target/debug/host "$@"
fi
if [ ! -f config/config.yaml ]; then
	target/debug/host config init http://localhost:7363
fi
exec target/debug/host serve
