#!/usr/bin/env bash
# Build the host and run it on this machine, for development.
#
#   scripts/run.sh               build and run it at http://localhost:7363
#   scripts/run.sh <command>     build and run one command, such as: config check
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

mkdir -p .run
go build -buildvcs=false -trimpath \
	-ldflags "-X main.commit=$( git rev-parse --short HEAD 2>/dev/null || echo unknown )" \
	-o .run/host .

if [ $# -gt 0 ]; then
	exec .run/host "$@"
fi
if [ ! -f config/config.yaml ]; then
	.run/host config init http://localhost:7363
fi
exec .run/host serve
