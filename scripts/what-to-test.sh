#!/usr/bin/env bash
# Say which tests the changes since the last commit need, one group in each line, as
# scripts/test.sh changed runs them. File names on stdin take the place of the changes.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

if [ -t 0 ] || [ "${1:-}" = changes ]; then
	changed="$( git -c core.quotePath=false status --porcelain --untracked-files=all --no-renames | cut -c4- )"
else
	changed="$( cat )"
fi
# touches <pattern for the names of files>
touches() {
	grep -qE "$1" <<<"$changed"
}

# Text for people is in no test.
! grep -vE '^PLAN/|^[^/]*\.md$|^$' <<<"$changed" | grep -q . || echo "main"

# One browser is enough here, because all three are in the full tests.
specs=()
if touches '^shell/|^lib/|^src/(web|wire|people|connection|encryption|main\.rs)|^tests/browser/[a-z.]+\.(js|json|yaml)$' \
	&& grep -vE '^src/web/(tests|listener|lambdas)|\.spec\.js$|^tests/browser/ask\.js$' <<<"$changed" \
		| grep -qE '^shell/|^lib/|^src/(web|wire|people|connection|encryption|main\.rs)|^tests/browser/[a-z.]+\.(js|json|yaml)$'; then
	echo "browser --project=chromium"
else
	! touches '^src/(docs|query|store|room)|^tests/browser/repo/' \
		|| specs+=( docs query fields sealed keyed readable )
	! touches '^src/(attached|disk|docs|room)|^tests/browser/files\.js$|^src/web/contents' || specs+=( files filesreadable )
	! touches '^src/(jobs|lambdas|sandboxes|runner|pieces|releases|repos|keys)|^src/web/lambdas' || specs+=( jobs keyed readable )
	! touches '^src/outside/hosts' || specs+=( outside )
	! touches '^src/apps|^src/pieces' || specs+=( owner )
	while read -r spec; do
		[ -z "$spec" ] || specs+=( "$spec" )
	done <<<"$( sed -nE 's|^tests/browser/([a-z_]+)\.spec\.js$|\1|p' <<<"$changed" )"
	if [ "${#specs[@]}" -gt 0 ]; then
		names="$( printf '%s.spec.js\n' "${specs[@]}" | sort -u | tr '\n' ' ' )"
		echo "browser --project=chromium ${names% }"
	fi
fi

! touches '^skill/|^src/check/|^lib/|^tests/browser/(fixtures|host|fits|playwright\.config)\.js$' || echo "skill"

parts=()
! touches '^crates/(runner|guest|link|wasm|quickjs)/|^docker/runner|^tests/apps/lambdas/' || parts+=( machines )
! touches '^crates/(runner|guest|link)/|^docker/(runner|builder)' || parts+=( builds )
! touches '^src/(runner|sandboxes|jobs|lambdas|outside)|^src/web/(listener|lambdas|tests/)|^crates/(link|wasm|quickjs)/|^tests/browser/repo/lambdas/' \
	|| parts+=( host )
! touches '^docker/|^crates/sites/|^src/(outside|repos|sites)/|^src/main\.rs$|^tests/(container\.py|sandbox\.sh)$' || parts+=( containers )
! touches '^docker/builder/|^src/releases/|^src/runner/firecracker|^tests/(images\.py$|apps/(bad-)?images/)' \
	|| parts+=( images )
! touches '^docker/|^tests/deploy\.py$|^src/(restore|backup|update)' || parts+=( deploy )
! touches '^src/(packed|portal)/|^src/web/portal\.rs$|^build\.rs$|^crates/|^docker/(pack|runner)|^src/runner/|^tests/(packed\.py$|apps/packed/)' || parts+=( packed )
[ "${#parts[@]}" -eq 0 ] || echo "sandbox ${parts[*]}"
