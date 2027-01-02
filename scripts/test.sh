#!/usr/bin/env bash
# Check the format, look for mistakes in this machine's build and in the
# container's, and run every test.
#
#   scripts/test.sh changed     only what the changes since the last commit need
#   scripts/test.sh minimal     the basics, in about a minute
#   scripts/test.sh full        all of the ones below
#
#   scripts/test.sh             everything but the ones below
#   scripts/test.sh large       a file of 3 GB, which takes that much of the disk for a while, and
#                               somebody with 5,000 docs who moves
#   scripts/test.sh browser     the shell and its frame, in Chromium
#   scripts/test.sh skill       the example of the skill, as a repo of its own
#   scripts/test.sh sandbox     lambdas in virtual machines and in the real containers,
#                               on a machine that has KVM
#   scripts/test.sh iphone      the icon on the home screen, in a simulator. "full" leaves
#                               it out, because it needs a Mac with Xcode
#
# What follows "browser" goes to Playwright, such as --project=webkit. Only "full" does all
# three browsers, because the others can disturb whoever uses this machine. After "sandbox"
# can be the parts to do: machines, builds, host, containers, images, packed or deploy.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

# The machine with KVM works at the same time as this one. Everything here goes one after
# the other, because some tests look at how long something takes.
groups=
case "${1:-}" in
	full) groups=$'main\nlarge\nbrowser --project=chromium --project=firefox --project=webkit\nskill\nsandbox' ;;
	minimal) groups=$'main\nbrowser --project=chromium shell.spec.js docs.spec.js keyed.spec.js' ;;
	changed) groups="$( scripts/what-to-test.sh changes )" ;;
esac
if [ "${1:-}" = changed ] || [ -n "$groups" ]; then
	echo "To test:"
	echo "${groups:-nothing}"
	there=
	if machines="$( grep '^sandbox' <<<"$groups" )"; then
		log="$( mktemp )"
		# shellcheck disable=SC2086
		scripts/test.sh $machines >"$log" 2>&1 &
		there=$!
	fi
	failed=0
	while read -r group; do
		case "$group" in
			main) scripts/test.sh </dev/null || failed=1 ;;
			large) scripts/test.sh large </dev/null || failed=1 ;;
			skill) scripts/test.sh skill </dev/null || failed=1 ;;
			# shellcheck disable=SC2086
			browser*) scripts/test.sh $group </dev/null || failed=1 ;;
		esac
	done <<<"$groups"
	if [ -n "$there" ]; then
		wait "$there" || failed=1
		# The builds of the images say a lot.
		grep -vE '^#[0-9]+ |^$' "$log" || true
		rm -f "$log"
	fi
	[ "$failed" = 0 ] || { echo "error: some tests failed" >&2; exit 1; }
	echo "All of them passed"
	exit
fi

# Every save waits until the disk has it, which is most of the time that the tests take.
# In memory there is nothing to wait for.
use_memory() {
	if [ "$( uname )" = Darwin ]; then
		local name="host-tests-$$"
		disk="$( hdiutil attach -nomount ram://4194304 | tr -d '[:space:]' )"
		trap 'hdiutil detach -quiet -force "$disk"' EXIT
		diskutil quiet erasevolume APFS "$name" "$disk"
		export TMPDIR="/Volumes/$name"
	elif [ -w /dev/shm ]; then
		export TMPDIR=/dev/shm
	fi
}

if [ "${1:-}" = large ]; then
	cargo build --locked
	node tests/moving.js 5000
	exec node tests/large.js
fi

if [ "${1:-}" = browser ]; then
	shift
	cargo build --locked
	cd tests/browser
	# Only if something changed, because another run may be using what is there.
	[ node_modules/.package-lock.json -nt package-lock.json ] || npm ci --no-audit --no-fund
	case " $*" in
		*" --project"*) ;;
		*) set -- --project=chromium "$@" ;;
	esac
	npx playwright install chromium firefox webkit
	use_memory
	npx playwright test "$@"
	exit
fi

if [ "${1:-}" = skill ]; then
	# Where a new app would be: in a repo beside this one.
	folder="$( mktemp -d )"
	trap 'rm -rf "$folder"' EXIT
	ln -s "$PWD" "$folder/ProjectLambda"
	cp -R skill/host-app/example "$folder/apps"
	git init --quiet "$folder/apps"
	"$folder/apps/scripts/test.sh"
	exit
fi

if [ "${1:-}" = sandbox ]; then
	if [ -c /dev/kvm ]; then
		exec tests/sandbox.sh "${@:2}"
	fi
	settings="$( cargo run --quiet --locked --bin host -- config shell )"
	eval "$settings"
	if [ -z "$tests_machine" ]; then
		echo "error: this machine has no /dev/kvm. Write the SSH name of one that has it as" \
			"tests.machine in config/config.yaml" >&2
		exit 1
	fi
	# A folder of its own, apart from any other copy there, and without the settings.
	folder=".cache/projectlambda-sandbox-tests"
	trap 'ssh "$tests_machine" "rm -rf $folder"' EXIT
	ssh "$tests_machine" "mkdir -p $folder"
	rsync --archive --delete --exclude /.git --exclude target --exclude /data --exclude /.run \
		--exclude node_modules --exclude test-results --exclude /config/config.yaml --exclude '/config/secret.key*' \
		./ "$tests_machine:$folder/"
	# The apps in the repo beside this one are packed too.
	if [ -d ../ProjectLambdaApps/setup ]; then
		ssh "$tests_machine" "mkdir -p $folder/target/more-apps"
		rsync --archive --exclude /.git --exclude node_modules --exclude __pycache__ --exclude /tests \
			../ProjectLambdaApps/ "$tests_machine:$folder/target/more-apps/"
	fi
	ssh "$tests_machine" "cd $folder && tests/sandbox.sh ${*:2}"
	exit
fi

if [ "${1:-}" = iphone ]; then
	cargo build --locked
	exec tests/iphone/run.sh "${@:2}"
fi

# The first program of the virtual machines is only for Linux.
crates=( --package link --package runner --package wasm )
[ "$( uname )" != Linux ] || crates+=( --package guest )

scripts/format.py --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --no-default-features --features container -- -D warnings
cargo clippy --locked --all-targets --features portal -- -D warnings
cargo clippy --locked "${crates[@]}" --all-targets -- -D warnings
# The site server is a workspace of its own.
sites=( --locked --manifest-path crates/sites/Cargo.toml --target-dir target/sites )
cargo clippy "${sites[@]}" --all-targets -- -D warnings
use_memory
cargo test --locked
cargo test --locked "${crates[@]}"
cargo test "${sites[@]}"
# What an app that is packed with the portal has besides.
cargo test --locked --lib --features portal -- portal the_shell_fits_together
# The other test that is left out above needs tests/sandbox.sh.
cargo test --locked --lib -- --ignored a_page_that_sends_too_much
cargo test --locked --lib -- --ignored one_person_does_not_slow
cargo test --locked --lib -- --ignored many_large_notes
python3 tests/swap.py
python3 tests/ship.py
cargo build --locked --bins --examples
cargo build "${sites[@]}"
node tests/disk.js
node tests/retries.js
node tests/full_disk.js
node tests/breaking.js
node tests/killing.js
node tests/moving.js 600
node tests/connector.js
node tests/closed.js
node tests/closed.js readable
node tests/kept.js
node tests/tabs.js
node tests/sites.js
