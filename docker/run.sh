#!/usr/bin/env bash
# Build the two images, of the host and of its runner, and put new containers in the
# place of the old ones.
#
# The first run makes config/config.yaml and config/secret.key and stops, so
# that the address can be filled in. Everything that can go wrong is checked
# before the old containers are removed.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ $# -eq 0 ] || fail "docker/run.sh takes nothing. The settings are in config/config.yaml"
docker info >/dev/null 2>&1 || fail "Docker is not running, or this user cannot use it"
[ -c /dev/kvm ] || fail "this machine has no /dev/kvm, and lambdas run in virtual machines"
for file in "$config_file" "$secret_file"; do
	# Docker makes a folder when it has to mount a file that is not there.
	[ ! -d "$file" ] || fail "$file is a folder. Remove it and start again"
done

commit="$( git rev-parse --short HEAD 2>/dev/null || echo unknown )"
echo "Building commit $commit"
docker build --file docker/Dockerfile --build-arg "COMMIT=$commit" --tag "$image:next" .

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
[ "$sandboxes_runner" = firecracker ] \
	|| fail "sandboxes.runner is $sandboxes_runner, which is only for development. Nothing was changed"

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
threads="$( docker info --format '{{.NCPU}}' )"
[ "$sandboxes_cpu" -le "$threads" ] \
	|| fail "sandboxes.cpu is $sandboxes_cpu, and this machine has only $threads processors"

as_root -v "$data_dir:/data" "$image:next" -c '
	# The two folders of the runner can be there before the first start has worked.
	if ls -A /data | grep -qvxE "link|vm" && [ ! -e /data/host.db ]; then exit 3; fi
	find /data -path /data/vm -prune -o -exec chown -h "$1:$1" {} + && chmod 700 /data' sh "$container_user" \
	|| fail "$data_dir holds something else, or cannot be handed to the container's user"
as_root -v "$config_file:/config.yaml" -v "$secret_file:/secret.key" "$image:next" -c '
	chgrp "$1" /config.yaml /secret.key && chmod 660 /config.yaml && chmod 640 /secret.key' sh "$container_user" \
	|| fail "the container's user cannot be allowed to use the files in config/"

make_runner_folders "$image:next" "$data_dir" || fail "the runner has no folder in $data_dir"

# The runner. Its parts are in a folder of their own, because all of that folder goes
# to the build.
parts="$( mktemp -d )"
trap 'rm -rf "$parts"' EXIT
get_parts "$image:next" "$data_dir/vm" "$parts"
build_runner runner "$parts" "$runner:next" "$commit"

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

# The new containers, both from the same commit. The host stops first, so that its jobs have
# the time to save where they are while their sandboxes still run.
old_image="$( inspect '{{.Image}}' )"
if [ -n "$old_image" ]; then
	trap 'rm -rf "$parts"; docker start "$container" >/dev/null 2>&1 || true' EXIT
	docker stop "$container" >/dev/null
fi
old_runner="$( inspect '{{.Image}}' "$runner" )"
docker tag "$runner:next" "$runner:latest"
docker image rm "$runner:next" >/dev/null
if [ -n "$old_runner" ]; then
	docker stop "$runner" >/dev/null
	docker rm "$runner" >/dev/null
fi
# What the runner itself and Firecracker need comes on top.
start_runner "$runner" "$runner:latest" "$data_dir" \
	"$(( sandboxes_memory + 1000000000 ))" "$sandboxes_cpu"
wait_until_healthy "$runner"

# Without a new runner the old host goes on, for the pages at least.
trap 'rm -rf "$parts"' EXIT
docker tag "$image:next" "$image:latest"
docker image rm "$image:next" >/dev/null
[ -z "$old_image" ] || docker rm "$container" >/dev/null
# The host writes the repos that are added into the settings. It builds images again at night,
# by the clock of this machine.
clock=()
[ ! -f /etc/localtime ] || clock=( --volume "$( readlink -f /etc/localtime ):/etc/localtime:ro" )
docker run --detach \
	--name "$container" \
	--restart unless-stopped \
	--stop-timeout 45 \
	--init \
	--network "$docker_network" \
	--publish "$docker_bind_address:$port:$port" \
	--volume "$config_file:/app/config/config.yaml" \
	"${clock[@]}" \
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
wait_until_healthy "$container"

# The images before these are of no use any more, and would stay on the disk.
for old in "$old_image" "$old_runner"; do
	if [ -n "$old" ] && [ "$old" != "$( inspect '{{.Image}}' )" ] \
		&& [ "$old" != "$( inspect '{{.Image}}' "$runner" )" ]; then
		docker image rm "$old" >/dev/null 2>&1 || true
	fi
done
# The timer that sends the backups. It runs as this user, whose rclone knows the place.
units="$HOME/.config/systemd/user"
if command -v systemctl >/dev/null && systemctl --user show-environment >/dev/null 2>&1; then
	mkdir -p "$units"
	for unit in projectlambda-backup.service projectlambda-backup.timer; do
		sed "s|FOLDER|$PWD|" "docker/units/$unit" > "$units/$unit"
	done
	systemctl --user daemon-reload
	systemctl --user enable --quiet --now projectlambda-backup.timer \
		|| echo "The timer for the backups could not be started: systemctl --user status projectlambda-backup.timer" >&2
else
	echo "This user has no systemd, so something else has to run docker/backup.sh every few minutes" >&2
fi
echo "The host and its runner are up with commit $commit, on $docker_bind_address:$port"
echo "A sign-in link for the owner: docker/host.sh owner-link"
