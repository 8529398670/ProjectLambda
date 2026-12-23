#!/usr/bin/env bash
# Follow the host's log.
#
#   docker/logs.sh                the last 200 lines and what comes after
#   docker/logs.sh --since 1h     any options of docker logs instead
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ $# -gt 0 ] || set -- --tail 200 --follow
exec docker logs "$@" "$container"
