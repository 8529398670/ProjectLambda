#!/usr/bin/env bash
# Build the image and put a new container in the place of the old one.
#
# The first run makes config/config.yaml and config/secret.key and stops, so
# that the address can be filled in. Everything that can go wrong is checked
# before the old container is removed.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ $# -eq 0 ] || fail "docker/run.sh takes nothing. The settings are in config/config.yaml"
docker info >/dev/null 2>&1 || fail "Docker is not running, or this user cannot use it"
for file in "$config_file" "$secret_file"; do
	# Docker makes a folder when it has to mount a file that is not there.
	[ ! -d "$file" ] || fail "$file is a folder. Remove it and start again"
done

commit="$( git rev-parse --short HEAD 2>/dev/null || echo unknown )"
echo "Building commit $commit"
docker build --file docker/Dockerfile --build-arg "COMMIT=$commit" --tag "$image:next" .

as_root() {
	docker run --rm --network none --user 0:0 --entrypoint sh "$@"
}

# Settings.
if [ ! -f "$config_file" ] || [ ! -f "$secret_file" ]; then
	was_there=false
	[ ! -f "$config_file" ] || was_there=true
	mkdir -p config
	# Until the settings can be read, only the usual data folder is known.
	folder="$PWD/data"
	if [ "$was_there" = true ]; then
		settings="$( run_once -v "$config_file:/app/config/config.yaml:ro" -- config shell )"
		eval "$settings"
		case "$docker_data_dir" in
			/*) folder="$docker_data_dir" ;;
			*) folder="$PWD/${docker_data_dir#./}" ;;
		esac
	fi
	# Only root can look into the data folder. A new key could not open what is there.
	if [ ! -f "$secret_file" ] && [ -d "$folder" ] \
		&& as_root -v "$folder:/data:ro" "$image:next" -c 'test -e /data/host.db'; then
		fail "$secret_file is missing, and only that key can open $folder. Put it back from a backup"
	fi
	run_once -v "$PWD/config:/app/config" -- config init
	if [ "$was_there" = false ]; then
		echo
		echo "Write the host's address in $config_file, then run docker/run.sh again."
		echo "Keep a copy of $secret_file: nothing else can open the data."
		exit 0
	fi
fi
if ! run_once -v "$config_file:/app/config/config.yaml:ro" -- config check; then
	fail "$config_file has to be corrected first. Nothing was changed"
fi
settings="$( run_once -v "$config_file:/app/config/config.yaml:ro" -- config shell )"
eval "$settings"

# The data folder. It is handed to the container's user, so it must not be a
# folder with anything else in it.
case "$docker_data_dir" in
	/*) data_dir="${docker_data_dir%/}" ;;
	*) data_dir="$PWD/${docker_data_dir#./}" ;;
esac
case "$data_dir" in
	"" | "$HOME" | "$PWD" | "$PWD/") fail "docker.data_dir must be a folder of its own" ;;
esac
mkdir -p "$data_dir"

as_root -v "$data_dir:/data" "$image:next" -c '
	if [ -n "$( ls -A /data )" ] && [ ! -e /data/host.db ]; then exit 3; fi
	chown -R "$1:$1" /data && chmod 700 /data' sh "$container_user" \
	|| fail "$data_dir holds something else, or cannot be handed to the container's user"
as_root -v "$config_file:/config.yaml" -v "$secret_file:/secret.key" "$image:next" -c '
	chgrp "$1" /config.yaml /secret.key && chmod 640 /config.yaml /secret.key' sh "$container_user" \
	|| fail "the container's user cannot be allowed to read the files in config/"

# The network and the port.
wanted="$docker_subnet $docker_gateway"
found="$( docker network inspect --format '{{range .IPAM.Config}}{{.Subnet}} {{.Gateway}}{{end}}' \
	"$docker_network" 2>/dev/null || true )"
if [ -z "$found" ]; then
	docker network create --driver bridge --subnet "$docker_subnet" --gateway "$docker_gateway" \
		"$docker_network" >/dev/null || fail "the network $docker_network could not be made"
elif [ "$found" != "$wanted" ]; then
	fail "the network $docker_network has $found, and the settings say $wanted"
fi
if [ "$( inspect '{{.State.Running}}' )" != true ] \
	&& ( exec 3<>"/dev/tcp/$docker_bind_address/$port" ) 2>/dev/null; then
	fail "port $port is taken by something else"
fi
others="$( docker ps --filter "publish=$port" --format '{{.Names}}' | grep -vx "$container" || true )"
[ -z "$others" ] || fail "port $port is taken by the container $others"

# The new container.
old_image="$( inspect '{{.Image}}' )"
docker tag "$image:next" "$image:latest"
docker image rm "$image:next" >/dev/null
if [ -n "$old_image" ]; then
	docker stop "$container" >/dev/null
	docker rm "$container" >/dev/null
fi
docker run --detach \
	--name "$container" \
	--restart unless-stopped \
	--stop-timeout 20 \
	--init \
	--network "$docker_network" \
	--publish "$docker_bind_address:$port:$port" \
	--volume "$config_file:/app/config/config.yaml:ro" \
	--volume "$secret_file:/app/config/secret.key:ro" \
	--volume "$data_dir:/app/data" \
	--read-only \
	--tmpfs /tmp:rw,noexec,nosuid,nodev,size=64m \
	--cap-drop ALL \
	--security-opt no-new-privileges:true \
	--memory "$docker_memory" \
	--memory-swap "$docker_memory" \
	--cpus "$docker_cpus" \
	--cpu-shares 512 \
	--pids-limit "$docker_pids" \
	--ulimit core=0 \
	--log-opt max-size=10m \
	--log-opt max-file=3 \
	"$image:latest" >/dev/null
wait_until_healthy

# The image before this one is of no use any more, and would stay on the disk.
if [ -n "$old_image" ] && [ "$old_image" != "$( inspect '{{.Image}}' )" ]; then
	docker image rm "$old_image" >/dev/null 2>&1 || true
fi
echo "The host is up with commit $commit, on $docker_bind_address:$port"
echo "A sign-in link for the owner: docker/host.sh owner-link"
