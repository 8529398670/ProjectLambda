#!/usr/bin/env bash
# Send what the host wants to have in its backups, and delete what no backup needs any more.
#
# A timer runs this every few minutes (docker/run.sh sets it up). The host decides what to do,
# and this only does it: it asks for the next thing until there is none. It can break off at any
# time, because the host then asks for the same thing again. Where the backups go is backups.to
# in config/config.yaml, a place of the rclone of this user.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

# One at a time, also if one takes longer than until the next.
if command -v flock >/dev/null; then
	exec 9<"${BASH_SOURCE[0]}"
	flock --nonblock 9 || exit 0
fi

# A new version is being started, or the host is off. The next run is soon.
[ "$( inspect '{{.State.Running}}' )" = true ] || exit 0
host() { docker exec --interactive "$container" /app/host backup "$@"; }
command -v rclone >/dev/null || { echo "rclone is not installed on this machine" | host failed; exit 1; }

said="$( mktemp )"
trap 'rm -f "$said"' EXIT

# give_up tells the host why it did not work, with the last thing that rclone said.
give_up() {
	{ echo "$1: "; tail -n 3 "$said"; } | host failed || true
	fail "$1"
}

# look writes what is there under a name, and nothing if there is nothing.
look() {
	local code=0
	rclone lsjson --stat --hash --hash-type md5 "$1" 2>"$said" || code=$?
	# 3 and 4: there is no such folder or file.
	case "$code" in 0 | 3 | 4) ;; *) return 1 ;; esac
}

while true; do
	next="$( host next )" || fail "the host does not say what to do"
	# The place is last, because it can have spaces.
	read -r what name size to <<<"$next"
	place="${to%/}/$name"
	case "$to" in *:) place="$to$name" ;; esac
	case "$what" in
		nothing) exit 0 ;;
		send)
			: >"$said"
			if ! host read "$name" 2>>"$said" | rclone rcat --size "$size" "$place" 2>>"$said"; then
				give_up "$name could not be sent"
			fi
			found="$( look "$place" )" || give_up "nobody can tell whether $name is there"
			host done "$name" <<<"$found" 2>"$said" || give_up "$name is not there as it should be"
			;;
		delete)
			found="$( look "$place" )" || give_up "nobody can tell whether $name is there"
			if [ -n "$found" ] && [ "$found" != null ]; then
				rclone deletefile "$place" 2>"$said" || give_up "$name could not be deleted"
				found="$( look "$place" )" || give_up "nobody can tell whether $name is gone"
			fi
			host done "$name" <<<"$found" 2>"$said" || give_up "$name is still there"
			;;
		list)
			code=0
			all="$( rclone lsjson --recursive --files-only --hash --hash-type md5 "$to" 2>"$said" )" || code=$?
			case "$code" in
				0) ;;
				# Nothing was ever sent there.
				3) all="[]" ;;
				*) give_up "nobody can tell what is there" ;;
			esac
			host listed <<<"$all" 2>"$said" || give_up "the host cannot read the list of what is there"
			;;
		*) fail "the host wants something unknown: $what" ;;
	esac
done
