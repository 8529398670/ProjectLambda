#!/usr/bin/env bash
# Check the format, look for mistakes in this machine's build and in the
# container's, and run every test.
#
#   scripts/test.sh             everything but the three below
#   scripts/test.sh browser     the shell and its frame in three browsers
#   scripts/test.sh container   lambdas in the real container, with its limits
#   scripts/test.sh sandbox     virtual machines, on a machine that has KVM
#
# What follows "browser" goes to Playwright, such as --project=webkit.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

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

if [ "${1:-}" = browser ]; then
	shift
	cargo build --locked
	cd tests/browser
	npm ci --no-audit --no-fund
	npx playwright install chromium firefox webkit
	use_memory
	npx playwright test "$@"
	exit
fi

if [ "${1:-}" = container ]; then
	docker build --file docker/Dockerfile --tag projectlambda:test .
	exec python3 tests/container.py
fi

if [ "${1:-}" = sandbox ]; then
	if [ -c /dev/kvm ]; then
		exec tests/sandbox.sh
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
	rsync --archive --delete --exclude /.git --exclude /target --exclude /data --exclude /.run \
		--exclude node_modules --exclude /config/config.yaml --exclude '/config/secret.key*' \
		./ "$tests_machine:$folder/"
	ssh "$tests_machine" "cd $folder && tests/sandbox.sh"
	exit
fi

# The first program of the virtual machines is only for Linux.
crates=( --package link --package runner )
[ "$( uname )" != Linux ] || crates+=( --package guest )

scripts/format.py --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --features container -- -D warnings
cargo clippy --locked "${crates[@]}" --all-targets -- -D warnings
use_memory
cargo test --locked
cargo test --locked "${crates[@]}"
cargo test --locked --lib -- --ignored --test-threads=1
cargo build --locked --bins --examples
node tests/disk.js
python3 tests/sort_list.py
