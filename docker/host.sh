#!/usr/bin/env bash
# Run a command of the host in its running container.
#
#   docker/host.sh owner-link    print a sign-in link for the owner
#   docker/host.sh add-app FILE  add an app; FILE is a path inside the container, or - for
#                                one of this machine, such as: add-app - < todo.yaml
#   docker/host.sh add-repo NAME ADDRESS [--token]
#                                add a repo with pages and lambdas; with --token it asks for one
#   docker/host.sh releases      show how far every page and lambda is
#   docker/host.sh go-back NAME  bring back the version before, such as of tools/pages/film
#   docker/host.sh follow NAME   take new versions again after that
#   docker/host.sh build NAME    build the image of a lambda, such as tools/lambdas/film
#   docker/host.sh save-keys     print new keys that open backups, for the owner to save
#   docker/host.sh backups       show what is backed up
#   docker/host.sh help          every command
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ "$( inspect '{{.State.Running}}' )" = true ] || fail "the host is not running. Start it with docker/run.sh"
[ $# -gt 0 ] || set -- help
[ "$1" != serve ] || fail "the host is already running"
# It reads a token or an app from here.
exec docker exec --interactive "$container" /app/host "$@"
