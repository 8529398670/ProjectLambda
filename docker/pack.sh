#!/usr/bin/env bash
# Pack one app with the host into a container of its own, which runs on any machine with Docker.
#
#   docker/pack.sh <the slug of an app> > FILE
#
# FILE is for docker load. Its code and its settings are in it, but no docs and no secrets: an
# export brings the docs. README.md says how to run it.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ $# -eq 1 ] || fail "say which app, such as: docker/pack.sh todo > todo.tar"
[ ! -t 1 ] || fail "say where it goes, such as: docker/pack.sh $1 > $1.tar"
[ "$( inspect '{{.State.Running}}' )" = true ] || fail "the host is not running. Start it with docker/run.sh"

folder="$( mktemp -d )"
trap 'rm -rf "$folder"; docker image rm "$container:packing" "$runner:packing" >/dev/null 2>&1 || true' EXIT
# What runs now, and not what was built last.
for one in "$container" "$runner"; do
	docker tag "$( inspect '{{.Image}}' "$one" )" "$one:packing"
done
docker exec "$container" /app/host pack "$1" | tar -x -C "$folder"
# The two programs in it have users of their own, and both read this.
chmod -R u=rwX,go=rX "$folder"
packed="$container-$1"
docker build --file docker/packed.Dockerfile --build-arg "HOST=$container:packing" \
	--build-arg "RUNNER=$runner:packing" --tag "$packed" "$folder" >&2
docker save "$packed"
echo "Packed as $packed. It runs with what README.md says about packed apps." >&2
