#!/usr/bin/env bash
# Check the format, look for mistakes in this machine's build and in the
# container's, and run every test.
#
#   scripts/test.sh             everything but the two below
#   scripts/test.sh browser     the shell and its frame in three browsers
#   scripts/test.sh container   lambdas in the real container, with its limits
#
# What follows "browser" goes to Playwright, such as --project=webkit.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

if [ "${1:-}" = browser ]; then
	shift
	cargo build --locked
	cd tests/browser
	npm ci --no-audit --no-fund
	npx playwright install chromium firefox webkit
	exec npx playwright test "$@"
fi

if [ "${1:-}" = container ]; then
	docker build --file docker/Dockerfile --tag projectlambda:test .
	exec python3 tests/container.py
fi

scripts/format.py --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --features container -- -D warnings
cargo test --locked
python3 tests/sort_list.py
