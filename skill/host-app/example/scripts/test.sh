#!/usr/bin/env bash
# Check the apps, and run their tests against a host built from ProjectLambda, which has to be
# in the folder beside this one.
#
#   scripts/test.sh              everything
#   scripts/test.sh browser      only the browser tests
#
# What follows "browser" goes to Playwright, such as --project=chromium notes.spec.js.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
here="$PWD"
host="$( dirname "$here" )/ProjectLambda"
[ -x "$host/scripts/test.sh" ] || { echo "error: there is no ProjectLambda in $host" >&2; exit 1; }

browser() {
	"$host/scripts/test.sh" browser --config "$here/tests/playwright.config.js" "$@"
}

if [ "${1:-}" = browser ]; then
	browser "${@:2}"
	exit
fi
"$host/scripts/format.py" --check "$here"
"$host/scripts/run.sh" check "$here" --run
python3 tests/count_words.py
browser
