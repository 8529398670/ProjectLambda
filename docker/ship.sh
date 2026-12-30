#!/usr/bin/env bash
# Build the images of the newest commit here and send them to the machine that runs the host, which
# then compiles nothing.
#
#   docker/ship.sh
#
# gitPushUpdate.sh runs this between the commit and the push, so that the images are there when the
# other machine sees the push and runs docker/run.sh. If anything fails, nothing is pushed.
#
# Which machine that is belongs to this folder and not to the project. It is a name that ssh knows:
#
#   git config projectlambda.ship-to <ssh name>
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ $# = 0 ] || fail "docker/ship.sh takes nothing"
to="$( git config --get projectlambda.ship-to || true )"
[ -n "$to" ] || fail "say which machine runs the host: git config projectlambda.ship-to <ssh name>"

remote() {
	ssh -o BatchMode=yes -o ConnectTimeout=10 -o ServerAliveInterval=15 "$to" "$@"
}

full="$( git rev-parse --verify HEAD )"
commit="$( git rev-parse --short HEAD )"
all=()
for kind in $kinds; do
	all+=( "$shipped:$kind-$full" )
done

there="$( remote docker version --format "'{{.Server.Arch}}'" )" || fail "the other machine cannot be reached, or has no Docker"
if remote docker image inspect "${all[@]}" >/dev/null 2>&1; then
	echo "The images of commit $commit are there already"
	exit 0
fi
here="$( docker version --format '{{.Server.Arch}}' 2>/dev/null )" || fail "Docker is not running here"
[ "$here" = "$there" ] || fail "Docker here builds for $here, and the other machine needs $there"

# From the commit and not from this folder, so nothing gets in that is not a part of it.
work="$( mktemp -d )"
trap 'rm -rf "$work"; docker image rm "${all[@]}" >/dev/null 2>&1 || true' EXIT
code="$work/code"
parts="$work/parts"
mkdir "$code" "$parts"
git archive "$full" | tar -x -C "$code"
kept="$HOME/.cache/projectlambda/parts"
get_parts_here "$kept"
# Old ones stay in that folder, and the build is to get only its own.
while read -r name _; do
	cp "$kept/$name" "$parts/"
done < <( list_parts )

# The machine that runs the host has other programs too, and this one has the time.
jobs=4
echo "Building commit $commit"
build_host "$shipped:host-$full" "$commit" "$code"
build_examples "$shipped:tests-$full" "$commit" "$code"
build_runner runner "$parts" "$shipped:runner-$full" "$commit" "$code"
build_sites "$shipped:sites-$full" "$code"

echo "Sending the images"
docker save "${all[@]}" | gzip -1 | remote docker load >/dev/null || fail "the images could not be sent"
remote docker image inspect "${all[@]}" >/dev/null 2>&1 || fail "not all images have arrived"
echo "The images of commit $commit are there"
