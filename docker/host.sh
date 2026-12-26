#!/usr/bin/env bash
# Run a command of the host in its running container.
#
#   docker/host.sh owner-link [--sign-out] [--reset-2fa]
#                                print a sign-in link for the owner; --sign-out also signs out
#                                every device, and --reset-2fa takes away the owner's codes
#   docker/host.sh invite INSTANCE [--role user]
#                                print a link that gives somebody new an account in an instance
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
#   docker/host.sh export WHAT... [--passphrase-file FILE] > FILE
#                                seal an app and its data with a passphrase, which it asks for;
#                                WHAT is the slug of an app, collection:NAME or doc:COLLECTION/ID
#   docker/host.sh import - [--data-only | --replace | --as SLUG] [--yes] [--passphrase-file FILE] < FILE
#                                show what is in an export and take it in; nothing that is here
#                                already is changed, except the settings of the app with --replace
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

in_host() { docker exec --interactive "$container" /app/host "$@"; }

# Asks on the terminal, because stdin and stdout can be files.
ask_phrase() { # <file or nothing> <question>...
	local file="$1" first="" again="" question
	shift
	if [ -n "$file" ]; then
		head -n 1 "$file"
		return
	fi
	( : </dev/tty ) 2>/dev/null || fail "there is no terminal to ask for the passphrase. Use --passphrase-file"
	for question in "$@"; do
		first="$again"
		IFS= read -r -s -p "$question: " again </dev/tty 2>/dev/tty
		echo >/dev/tty
	done
	[ $# -eq 1 ] || [ "$first" = "$again" ] || fail "these are not the same"
	printf '%s\n' "$again"
}

export_it() {
	local what=() file="" phrase
	while [ $# -gt 0 ]; do
		case "$1" in
			--passphrase-file) file="${2:?a file}"; shift 2 ;;
			-*) fail "$1 is unknown" ;;
			*) what+=( "$1" ); shift ;;
		esac
	done
	[ ${#what[@]} -gt 0 ] || fail "say what to export, such as the slug of an app"
	[ ! -t 1 ] || fail "say where it goes, such as: docker/host.sh export ${what[0]} > ${what[0]//[:\/]/-}.export"
	phrase="$( ask_phrase "$file" "A passphrase for it, 12 characters or more" "Once more" )"
	printf '%s\n' "$phrase" | in_host export "${what[@]}"
	echo "It opens only with that passphrase. The host does not keep it." >&2
}

import_it() {
	local options=() file="" yes="" phrase id answer=""
	[ "${1:-}" = - ] || fail "the export has to come in here: docker/host.sh import - < FILE"
	shift
	while [ $# -gt 0 ]; do
		case "$1" in
			--passphrase-file) file="${2:?a file}"; shift 2 ;;
			--yes) yes=1; shift ;;
			--as) options=( --as "${2:?a slug}" ); shift 2 ;;
			--data-only | --replace) options=( "$1" ); shift ;;
			*) fail "$1 is unknown" ;;
		esac
	done
	[ ! -t 0 ] || fail "the export has to come in here: docker/host.sh import - < FILE"
	phrase="$( ask_phrase "$file" "Its passphrase" )"
	id="$( { printf '%s\n' "$phrase"; cat; } | in_host import - )"
	if [ -z "$yes" ]; then
		if ( : </dev/tty ) 2>/dev/null; then
			read -r -p "Take it in? [y/N] " answer </dev/tty 2>/dev/tty
		fi
		case "$answer" in
			y | Y | yes) ;;
			*)
				in_host import --drop "$id" </dev/null
				echo "Nothing was changed."
				return
				;;
		esac
	fi
	in_host import --take "$id" ${options[@]+"${options[@]}"} </dev/null
}

case "$1" in
	export)
		shift
		export_it "$@"
		exit 0
		;;
	import)
		# The steps of it can be used one by one too.
		if [ "${2:-}" != --take ] && [ "${2:-}" != --drop ]; then
			shift
			import_it "$@"
			exit 0
		fi
		;;
esac
# It reads a token or an app from here.
exec docker exec --interactive "$container" /app/host "$@"
