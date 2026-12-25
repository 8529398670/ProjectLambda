#!/usr/bin/env bash
# Have another machine look if the host is up, because a host that is down cannot say so. It
# asks at the public address, so it also notices when the way there is down.
#
# On this machine, with the settings of the host in config/config.yaml:
#   scripts/watch.sh install <ssh name>   put it there, and start it every 5 minutes
# On that machine, in ~/.projectlambda-watch:
#   ./watch.sh run                        look once
set -euo pipefail
umask 077
here="$( cd "$( dirname "${BASH_SOURCE[0]}" )" && pwd )"

fail() {
	echo "error: $*" >&2
	exit 1
}

install() { # <ssh name>
	cd "$here/.."
	local there="${1:?the name of the other machine for ssh}" settings
	settings="$( scripts/run.sh config watch )"
	ssh "$there" 'mkdir -p ~/.projectlambda-watch && chmod 700 ~/.projectlambda-watch && tar -xf - -C ~/.projectlambda-watch' \
		< <( COPYFILE_DISABLE=1 tar -cf - -C scripts watch.sh )
	ssh "$there" 'umask 077 && cat >~/.projectlambda-watch/settings' <<<"$settings"
	ssh "$there" '~/.projectlambda-watch/watch.sh begin'
}

begin() {
	command -v curl >/dev/null || fail "curl is missing here"
	if [ "$( uname )" = Darwin ]; then
		local file="$HOME/Library/LaunchAgents/projectlambda-watch.plist"
		mkdir -p "$( dirname "$file" )"
		cat >"$file" <<-END
			<?xml version="1.0" encoding="UTF-8"?>
			<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
			<plist version="1.0"><dict>
				<key>Label</key><string>projectlambda-watch</string>
				<key>ProgramArguments</key><array><string>$here/watch.sh</string><string>run</string></array>
				<key>StartInterval</key><integer>300</integer>
				<key>RunAtLoad</key><true/>
			</dict></plist>
		END
		launchctl bootout "gui/$( id -u )/projectlambda-watch" 2>/dev/null || true
		launchctl bootstrap "gui/$( id -u )" "$file" || launchctl bootstrap "user/$( id -u )" "$file"
	else
		local units="$HOME/.config/systemd/user"
		mkdir -p "$units"
		printf '[Service]\nType=oneshot\nExecStart=%s run\n' "$here/watch.sh" >"$units/projectlambda-watch.service"
		printf '[Timer]\nOnBootSec=2min\nOnUnitInactiveSec=5min\n\n[Install]\nWantedBy=timers.target\n' \
			>"$units/projectlambda-watch.timer"
		# It also runs while nobody is signed in there.
		loginctl enable-linger 2>/dev/null || echo "It only runs while somebody is signed in there" >&2
		systemctl --user daemon-reload
		systemctl --user enable --quiet --now projectlambda-watch.timer
	fi
	echo "It is set up in $here"
}

# look asks once. The second failure in a row is told, and so is the end of that. A message that
# cannot be sent is tried again the next time.
look() {
	cd "$here"
	[ -f settings ] || fail "there are no settings here. Run scripts/watch.sh install for this machine"
	source ./settings
	local said failed
	said="$( curl --silent --max-time 30 "$address/_host/health" | head -c 100 || true )"
	failed="$( cat failed 2>/dev/null || echo 0 )"
	if [ "$said" = ok ]; then
		[ ! -f told ] || tell "The host is up again."
		rm -f failed told
		return
	fi
	echo "$(( failed + 1 ))" >failed
	[ "$failed" -ge 1 ] && [ ! -f told ] || return 0
	tell "The host does not answer."
	touch told
}

# tell gives everything to curl on its stdin, because everyone on a machine can see how a program
# was started.
tell() { # <text>
	printf 'data-urlencode = "%s"\n' "token=$token" "user=$user" "title=Your host" "message=$1" "url=$address" \
		| curl --config - --fail --silent --show-error --max-time 30 --output /dev/null "$sender"
}

case "${1:-}" in
	install) install "${2:-}" ;;
	begin) begin ;;
	run) look ;;
	*) sed -n '2,/^set /p' "${BASH_SOURCE[0]}" | sed '$d;s/^# \{0,1\}//'; exit 1 ;;
esac
