#!/usr/bin/env bash
# Have another machine test the backups: from time to time it gets the newest one, puts it back,
# looks at all of it, and tells the host. It needs an encrypted disk, because it has the keys.
#
# On this machine, with the settings of the host in config/config.yaml:
#   scripts/restore-test.sh install <ssh name>   put it there, and start it every hour to see if
#                                                it is time
# On that machine, in ~/.projectlambda-test:
#   ./restore-test.sh save-keys                  keep the keys that come in, which are printed by:
#                                                docker/host.sh save-keys
#   ./restore-test.sh run                        test if it is time
#   ./restore-test.sh run now                    test now
set -euo pipefail
umask 077
here="$( cd "$( dirname "${BASH_SOURCE[0]}" )" && pwd )"

fail() {
	echo "error: $*" >&2
	exit 1
}

install() { # <ssh name>
	cd "$here/.."
	local there="${1:?the name of the other machine for ssh}" system folder settings program
	settings="$( scripts/run.sh config shell )"
	eval "$settings"
	[ -n "$backups_to" ] || fail "backups.to in config/config.yaml does not say where the backups are"
	system="$( ssh "$there" 'uname -sm' )"
	folder="$( mktemp -d )"
	trap 'rm -rf "$folder"' EXIT
	echo "Building the host for $system"
	if [ "$system" = "$( uname -sm )" ]; then
		HOST_COMMIT="$( git rev-parse --short HEAD )" cargo build --release --locked --quiet
		cp target/release/host "$folder/host"
	else
		case "$system" in
			"Linux x86_64") program=linux/amd64 ;;
			"Linux aarch64") program=linux/arm64 ;;
			"Darwin arm64")
				rustup target add aarch64-apple-darwin >/dev/null 2>&1 || fail "only a Mac can build for a Mac"
				cargo build --release --locked --quiet --target aarch64-apple-darwin
				cp target/aarch64-apple-darwin/release/host "$folder/host"
				;;
			*) fail "nothing here can build for $system" ;;
		esac
		[ -f "$folder/host" ] || docker build --platform "$program" --file docker/Dockerfile --target program \
			--build-arg FEATURES= --output "$folder" .
	fi
	cp scripts/restore-test.sh "$folder/"
	{
		for name in address backups_to restore_test_every restore_test_keep; do
			printf '%s=%q\n' "$name" "${!name}"
		done
	} >"$folder/settings"
	ssh "$there" 'mkdir -p ~/.projectlambda-test && chmod 700 ~/.projectlambda-test && tar -xf - -C ~/.projectlambda-test' \
		< <( COPYFILE_DISABLE=1 tar -cf - -C "$folder" host restore-test.sh settings )
	ssh "$there" '~/.projectlambda-test/restore-test.sh begin'
}

# begin starts it every hour. It is time only every few days, but the machine can be asleep.
begin() {
	command -v rclone >/dev/null || echo "rclone is missing here. Install it, with a login that may only read" >&2
	command -v git >/dev/null || echo "git is missing here. Install it" >&2
	if [ "$( uname )" = Darwin ]; then
		local file="$HOME/Library/LaunchAgents/projectlambda-restore-test.plist"
		mkdir -p "$( dirname "$file" )"
		cat >"$file" <<-END
			<?xml version="1.0" encoding="UTF-8"?>
			<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
			<plist version="1.0"><dict>
				<key>Label</key><string>projectlambda-restore-test</string>
				<key>ProgramArguments</key><array><string>$here/restore-test.sh</string><string>run</string></array>
				<key>EnvironmentVariables</key><dict><key>PATH</key><string>$PATH:/opt/homebrew/bin:/usr/local/bin</string></dict>
				<key>StartInterval</key><integer>3600</integer>
				<key>RunAtLoad</key><true/>
				<key>ProcessType</key><string>Background</string>
				<key>StandardErrorPath</key><string>$here/log</string>
				<key>StandardOutPath</key><string>$here/log</string>
			</dict></plist>
		END
		launchctl bootout "gui/$( id -u )/projectlambda-restore-test" 2>/dev/null || true
		launchctl bootstrap "gui/$( id -u )" "$file" || launchctl bootstrap "user/$( id -u )" "$file"
	else
		local units="$HOME/.config/systemd/user"
		mkdir -p "$units"
		printf '[Service]\nType=oneshot\nExecStart=%s run\nNice=19\nIOSchedulingClass=idle\n' "$here/restore-test.sh" \
			>"$units/projectlambda-restore-test.service"
		printf '[Timer]\nOnBootSec=5min\nOnUnitInactiveSec=1h\n\n[Install]\nWantedBy=timers.target\n' \
			>"$units/projectlambda-restore-test.timer"
		# It also runs while nobody is signed in there.
		loginctl enable-linger 2>/dev/null || echo "It only runs while somebody is signed in there" >&2
		systemctl --user daemon-reload
		systemctl --user enable --quiet --now projectlambda-restore-test.timer
	fi
	echo "It is set up in $here"
	[ -f "$here/keys" ] || echo "It needs the saved keys: ./restore-test.sh save-keys"
}

save_keys() {
	local said
	said="$( cat )"
	case "$said" in *"code: "*) ;; *) fail "these are not the keys that docker/host.sh save-keys prints" ;; esac
	# Older backups can still need the older ones.
	printf '%s\n\n' "$said" >>"$here/keys"
	echo "They are kept. Type this in on the host's own screen: ${said##*code: }"
}

run_test() { # [now]
	cd "$here"
	[ -f settings ] && [ -f keys ] || exit 0
	source ./settings
	exec 8>lock.file
	# macOS has no flock, and there launchd starts no second one.
	if command -v flock >/dev/null; then flock --nonblock 8 || exit 0; fi
	# What an earlier run left open that was ended in the middle.
	rm -rf opened
	local now last started
	now="$( date +%s )"
	last="$( cat last 2>/dev/null || echo 0 )"
	[ "${1:-}" = now ] || [ "$(( now - last ))" -ge "$restore_test_every" ] || exit 0
	trap 'rm -rf "$here/opened"' EXIT
	trap 'exit 1' INT TERM HUP
	started="$now"
	mkdir -p files/nightly files/access
	local place="${backups_to%/}/" night
	case "$backups_to" in *:) place="$backups_to" ;; esac
	# Without the network it is tried again in an hour, and the host says so if that goes on.
	night="$( rclone lsf --files-only "${place}nightly" | sort | tail -n 1 )"
	[ -n "$night" ] || fail "there is no backup in $backups_to"
	rclone copyto "${place}nightly/$night" "files/nightly/$night"
	rclone sync "${place}access" files/access
	if ./host restore names files <keys >names; then
		rclone copy --files-from names "$backups_to" files || true
	fi
	local report good=true
	report="$( ./host test-backup files --took "$(( $( date +%s ) - started ))" <keys )" || good=false
	[ -n "$report" ] || fail "the test itself did not work"
	if [ "$good" = true ]; then
		mkdir -p passed
		cp names "passed/$night"
	else
		# A damaged copy is not taken for a good one the next time.
		rm -f "files/nightly/$night"
	fi
	forget
	curl --fail --silent --show-error --max-time 60 --retry 5 --data-binary @- "$address/_host/tested" <<<"$report" >/dev/null
	date +%s >last
	[ "$good" = true ] || fail "the backup $night is not good"
	echo "$( date ): the backup $night is good"
}

# forget deletes what none of the newest good backups needs.
forget() {
	mkdir -p passed
	local old name
	ls passed | sort -r | tail -n "+$(( restore_test_keep + 1 ))" | while read -r old; do
		rm -f "passed/$old"
	done
	cat passed/* names 2>/dev/null | sort -u >wanted
	{ ls passed | sed 's|^|nightly/|'; } >>wanted
	( cd files && find . -type f ! -path './access/*' | sed 's|^\./||' ) | while read -r name; do
		grep -Fqx -- "$name" wanted || rm -f "files/$name"
	done
	rm -f wanted names
}

case "${1:-}" in
	install) install "${2:-}" ;;
	begin) begin ;;
	save-keys) save_keys ;;
	run) run_test "${2:-}" ;;
	*) sed -n '2,/^set /p' "${BASH_SOURCE[0]}" | sed '$d;s/^# \{0,1\}//'; exit 1 ;;
esac
