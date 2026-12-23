# What the scripts in docker/ share. It is sourced from the project's own folder.

container=projectlambda
image=projectlambda
# The user in the image, which owns the data folder.
container_user=10001

config_file="$PWD/config/config.yaml"
secret_file="$PWD/config/secret.key"

fail() {
	echo "error: $*" >&2
	exit 1
}

# Runs the host's binary in a container that can do nothing but read or write
# what is mounted, as the user who runs the script.
#
#   run_once <docker options> -- <what the host gets>
run_once() {
	local options=()
	while [ "$1" != "--" ]; do
		options+=( "$1" )
		shift
	done
	shift
	docker run --rm --network none --read-only --cap-drop ALL \
		--security-opt no-new-privileges:true --user "$( id -u ):$( id -g )" \
		"${options[@]}" "$image:next" "$@"
}

# Prints one thing about the host's container, and nothing if there is none.
inspect() {
	docker container inspect --format "$1" "$container" 2>/dev/null || true
}

wait_until_healthy() {
	local state
	for _ in $( seq 60 ); do
		state="$( inspect '{{.State.Status}} {{.RestartCount}}' )"
		[ "$state" = "running 0" ] || break
		[ "$( inspect '{{.State.Health.Status}}' )" != healthy ] || return 0
		sleep 0.5
	done
	docker logs --tail 40 "$container" >&2 || true
	fail "the host does not answer. The end of its log is above"
}
