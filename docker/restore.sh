#!/usr/bin/env bash
# Put the host back from its backups, on a new machine and in an empty checkout.
#
#   docker/restore.sh <place> [--from <day>] [--without-missing] < saved-keys
#
#   docker/restore.sh <place> --only <what> --to <file> [--from <day>] [--without-missing] < saved-keys
#
# The second form puts nothing back. It makes an export of a part of a backup, also of what was
# deleted for good since then, and docker/host.sh import takes that in. <what> is app:<slug>,
# collection:<name> or doc:<collection>/<id>, and can be given more than once. It asks for a
# passphrase, or takes the first line of --passphrase-file <file>. It runs on any machine with
# Docker, also beside a running host.
#
#   docker/restore.sh local
#
# The third form is for an update that has damaged something. It puts the records back that this
# host copied right before its last update, and needs no keys. What was there is kept in
# backups/replaced of the data folder until the next update. If the new version is what does the
# damage, docker/run.sh previous comes first.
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

# The host is stopped only for as long as it takes.
restore_local() {
	is_there "$container" || fail "there is no host here"
	if command -v flock >/dev/null; then
		exec 9<docker/run.sh
		flock --timeout 900 9 || fail "docker/run.sh is running"
	fi
	local version folder
	version="$( inspect '{{.Image}}' )"
	folder="$( inspect '{{range .Mounts}}{{if eq .Destination "/app/data"}}{{.Source}}{{end}}{{end}}' )"
	[ -n "$folder" ] || fail "the container has no data folder"
	docker stop "$container" >/dev/null
	local code=0
	docker run --rm --network none --read-only --cap-drop ALL --security-opt no-new-privileges:true \
		--volume "$config_file:/app/config/config.yaml:ro" --volume "$secret_file:/app/config/secret.key:ro" \
		--volume "$folder:/app/data" --tmpfs /tmp "$version" restore local || code=$?
	docker start "$container" >/dev/null
	wait_until_healthy "$container"
	[ "$code" = 0 ] || fail "nothing was put back, and the host is up again"
}

[ $# -gt 0 ] || fail "say where the backups are, such as gdrive:HostBackups"
if [ "$*" = local ]; then
	restore_local
	exit 0
fi
from="$1"
shift
options=( "$@" )
day=() rest=() only=() to="" phrase_file=""
while [ $# -gt 0 ]; do
	case "$1" in
		--from) day=( --from "${2:?a day like 2027-01-31}" ); shift 2 ;;
		--only) only+=( --only "${2:?app:<slug>, collection:<name> or doc:<collection>/<id>}" ); shift 2 ;;
		--to) to="${2:?a file}"; shift 2 ;;
		--passphrase-file) phrase_file="${2:?a file}"; shift 2 ;;
		--without-missing) rest+=( "$1" ); shift ;;
		*) fail "$1 is unknown" ;;
	esac
done
docker info >/dev/null 2>&1 || fail "Docker is not running, or this user cannot use it"
if [ ${#only[@]} -gt 0 ]; then
	[ -n "$to" ] || fail "--to says where the export goes"
	[ ! -e "$to" ] || fail "$to is there already"
	to="$( cd "$( dirname "$to" )" && pwd )/$( basename "$to" )"
	if [ -n "$phrase_file" ]; then
		phrase="$( head -n 1 "$phrase_file" )"
	else
		( : </dev/tty ) 2>/dev/null || fail "there is no terminal to ask for a passphrase. Use --passphrase-file"
		IFS= read -r -s -p "A passphrase for the export, 12 characters or more: " phrase </dev/tty 2>/dev/tty
		echo >/dev/tty
	fi
fi
[ ${#only[@]} -gt 0 ] || [ -z "$( inspect '{{.Image}}' )" ] || fail "there is a host on this machine already"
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

if [ ${#only[@]} -gt 0 ]; then
	# What is open is gone with the container, and only its owner can read it until then.
	room="$( mktemp -d "$( dirname "$to" )/.restore.XXXXXX" )"
	trap 'rm -rf "$room"; rm -f "${list:-}"' EXIT
	printf '%s\n%s\n' "$phrase" "$keys" | run_once --interactive -v "$files:/from:ro" -v "$room:/room" \
		--workdir /room --tmpfs /tmp -- restore /from "${only[@]}" --to /room/export \
		${day[@]+"${day[@]}"} ${rest[@]+"${rest[@]}"}
	mv "$room/export" "$to"
	unset keys phrase
	[ -d "$from" ] || rm -rf "$files"
	echo "It is in $to. Bring it back with: docker/host.sh import - < $to"
	exit 0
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

docker/run.sh --build
echo "Sign in with the recovery key at $address"
