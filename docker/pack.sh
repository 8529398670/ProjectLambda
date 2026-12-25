#!/usr/bin/env bash
# Pack one app with the host into a container of its own, which runs on any machine with Docker.
#
#   docker/pack.sh <the slug of an app> [--portal] > FILE
#
# FILE is for docker load. Its code and its settings are in it, but no docs and no secrets: an
# export brings the docs. README.md says how to run it.
#
# With --portal, ProjectPortal can manage it. The host is compiled once more for that, from the
# commit that runs here, because the main host has nothing of it.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

app="" portal=false
for word in "$@"; do
	case "$word" in
		--portal) portal=true ;;
		-*) fail "there is no $word. Only --portal can come after the app" ;;
		*) [ -z "$app" ] || fail "one app at a time, such as: docker/pack.sh $app > $app.tar"
			app="$word" ;;
	esac
done
[ -n "$app" ] || fail "say which app, such as: docker/pack.sh todo > todo.tar"
[ ! -t 1 ] || fail "say where it goes, such as: docker/pack.sh $* > $app.tar"
[ "$( inspect '{{.State.Running}}' )" = true ] || fail "the host is not running. Start it with docker/run.sh"
if [ "$portal" = true ]; then
	# Its own addresses begin like this.
	case "$app" in api | login) fail "an app with the slug $app cannot be packed with --portal" ;; esac
	runs="$( docker exec "$container" /app/host version )"
	here="$( git rev-parse --short HEAD 2>/dev/null || echo unknown )"
	[ "$here" = unknown ] || [ "$here" = "$runs" ] \
		|| fail "the host runs commit $runs, and this folder has $here. Run docker/run.sh first"
fi

folder="$( mktemp -d )"
trap 'rm -rf "$folder"; docker image rm "$container:packing" "$runner:packing" >/dev/null 2>&1 || true' EXIT
# What runs now, and not what was built last.
docker tag "$( inspect '{{.Image}}' "$runner" )" "$runner:packing"
docker exec "$container" /app/host pack "$app" | tar -x -C "$folder"
# The two programs in it have users of their own, and both read this.
chmod -R u=rwX,go=rX "$folder"
if [ "$portal" = true ]; then
	docker build --file docker/Dockerfile --build-arg "COMMIT=$runs" \
		--build-arg FEATURES=container,portal --tag "$container:packing" . >&2
else
	docker tag "$( inspect '{{.Image}}' )" "$container:packing"
fi
packed="$container-$app"
docker build --file docker/packed.Dockerfile --build-arg "HOST=$container:packing" \
	--build-arg "RUNNER=$runner:packing" --tag "$packed" "$folder" >&2
docker save "$packed"
echo "Packed as $packed. It runs with what README.md says about packed apps." >&2
