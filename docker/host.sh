#!/usr/bin/env bash
# Run a command of the host in its running container.
#
#   docker/host.sh owner-link    print a sign-in link for the owner
#   docker/host.sh add-app FILE  add an app; FILE is a path inside the container
#   docker/host.sh build NAME    build the image of a lambda, such as tools/lambdas/film
#   docker/host.sh help          every command
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ "$( inspect '{{.State.Running}}' )" = true ] || fail "the host is not running. Start it with docker/run.sh"
[ $# -gt 0 ] || set -- help
[ "$1" != serve ] || fail "the host is already running"
exec docker exec "$container" /app/host "$@"
