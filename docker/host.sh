#!/usr/bin/env bash
# Run a command of the host in its running container.
#
#   docker/host.sh owner-link [--sign-out]
#                                print a sign-in link for the owner; --sign-out also signs out
#                                every device
#   docker/host.sh start-over [--back]
#                                for an owner who lost every device, passkey and recovery key: the
#                                next link makes a new recovery key; --back undoes that
#   docker/host.sh new-secret-key
#                                give the host another secret.key, if someone may have seen it; it
#                                is down for that long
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

# The key can only be changed while nothing has the data open. What was ended in the middle goes on
# from there, so the host does not have to be running before.
new_secret_key() {
	is_there "$container" || fail "there is no host here. Start it with docker/run.sh"
	if command -v flock >/dev/null; then
		exec 9<docker/run.sh
		flock --timeout 900 9 || fail "docker/run.sh is running"
	fi
	local version folder
	version="$( inspect '{{.Image}}' )"
	folder="$( inspect '{{range .Mounts}}{{if eq .Destination "/app/data"}}{{.Source}}{{end}}{{end}}' )"
	[ -n "$folder" ] || fail "the container has no data folder"
	docker stop "$container" >/dev/null
	# It gives every file to who had the one before, so it has to be root.
	if ! docker run --rm --network none --user 0:0 --volume "$PWD/config:/app/config" \
		--volume "$folder:/app/data" "$version" new-secret-key; then
		as_root --volume "$folder:/data:ro" "$version" -c 'test ! -e /data/new-key' \
			|| fail "it ended in the middle. Run docker/host.sh new-secret-key again: the host waits for that"
		docker start "$container" >/dev/null
		fail "nothing was changed, and the host is starting again"
	fi
	docker start "$container" >/dev/null
	wait_until_healthy "$container"
	echo "The host is up again. Everyone is signed out: docker/host.sh owner-link"
}
if [ "$*" = new-secret-key ]; then
	new_secret_key
	exit 0
fi

[ "$( inspect '{{.State.Running}}' )" = true ] || fail "the host is not running. Start it with docker/run.sh"
[ $# -gt 0 ] || set -- help
[ "$1" != serve ] || fail "the host is already running"
# It reads a token or an app from here.
exec docker exec --interactive "$container" /app/host "$@"
