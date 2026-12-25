#!/usr/bin/env bash
# Put the host back from its backups, on a new machine and in an empty checkout.
#
#   docker/restore.sh <place> [--from <day>] [--without-missing] < saved-keys
#
# The place is where the backups are, such as gdrive:HostBackups for rclone, or a folder with a
# copy of all of it. The keys are what docker/host.sh save-keys has printed, whole. If backups
# from before the last keys are needed too, the older ones can come in the same file. They stay
# in memory. Only what the host itself needs of them goes to config/secret.key.
#
# It can break off at any time and be started again. Nothing is in its place before all of it
# was checked.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ $# -gt 0 ] || fail "say where the backups are, such as gdrive:HostBackups"
from="$1"
shift
options=( "$@" )
day=() rest=()
while [ $# -gt 0 ]; do
	case "$1" in
		--from) day=( --from "${2:?a day like 2027-01-31}" ); shift 2 ;;
		--without-missing) rest+=( "$1" ); shift ;;
		*) fail "$1 is unknown" ;;
	esac
done
docker info >/dev/null 2>&1 || fail "Docker is not running, or this user cannot use it"
[ -z "$( inspect '{{.Image}}' )" ] || fail "there is a host on this machine already"
[ ! -t 0 ] || echo "Paste the saved keys, and end with Ctrl+D" >&2
keys="$( cat )"
[ -n "$keys" ] || fail "the saved keys have to come in here: docker/restore.sh $from < saved-keys"

commit="$( git rev-parse --short HEAD 2>/dev/null || echo unknown )"
echo "Building commit $commit"
docker build --quiet --file docker/Dockerfile --build-arg "COMMIT=$commit" --tag "$image:next" . >/dev/null

# with_keys <docker options> -- <what the host gets>
with_keys() { printf '%s\n' "$keys" | run_once --interactive "$@"; }

if [ -d "$from" ]; then
	files="$( cd "$from" && pwd )"
else
	command -v rclone >/dev/null || fail "rclone is not installed on this machine"
	files="$PWD/.run/restore"
	mkdir -p "$files/nightly"
	place="${from%/}/"
	case "$from" in *:) place="$from" ;; esac
	# The newest one, or the newest of that day.
	night="$( rclone lsf --files-only "${place}nightly" | grep "^${day[1]:-}" | sort | tail -n 1 || true )"
	[ -n "$night" ] || fail "there is no such backup in $from"
	echo "Getting nightly/$night"
	rclone copyto "${place}nightly/$night" "$files/nightly/$night"
	rclone copy "${place}access" "$files/access" 2>/dev/null || fail "what came after the backup could not be read"
	list="$( mktemp )"
	trap 'rm -f "$list"' EXIT
	with_keys -v "$files:/from:ro" -- restore names /from ${day[@]+"${day[@]}"} >"$list"
	echo "Getting $( wc -l <"$list" | tr -d ' ' ) files"
	# What is missing there is named below.
	rclone copy --files-from "$list" "$from" "$files" || echo "Not all of it could be copied" >&2
fi

# The settings say where the data goes, so they come first.
mkdir -p config
with_keys -v "$files:/from:ro" -v "$PWD/config:/app/config" -- restore settings /from ${day[@]+"${day[@]}"}
settings="$( run_once -v "$config_file:/app/config/config.yaml:ro" -- config shell )"
eval "$settings"
case "$docker_data_dir" in
	/*) data_dir="${docker_data_dir%/}" ;;
	*) data_dir="$PWD/${docker_data_dir#./}" ;;
esac
mkdir -p "$data_dir"
with_keys -v "$files:/from:ro" -v "$PWD/config:/app/config" -v "$data_dir:/app/data" \
	--tmpfs /tmp -- restore /from ${options[@]+"${options[@]}"}
unset keys
[ -d "$from" ] || rm -rf "$files"

docker/run.sh
echo "Sign in with the recovery key at $address"
