#!/usr/bin/env bash
# Get the two images, of the host and of its runner, and put new containers in the
# place of the old ones. If the new ones do not work, the old ones come back.
#
#   docker/run.sh             start this version
#   docker/run.sh --build     the same, and build it here also if nobody is at the terminal
#   docker/run.sh previous    go back to the version before, which is still there
#
# It takes the images that docker/ship.sh sent for this commit. Without them it builds its own, but
# only for somebody at a terminal: a build is hard work for a machine that also runs other programs.
#
# The first run makes config/config.yaml and config/secret.key and stops, so
# that the address can be filled in. It can break off at any time, and the next run
# puts things right first (docker/swap.sh).
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh
source docker/swap.sh

case "$*" in
	"" | previous | --build) ;;
	*) fail "docker/run.sh takes nothing but previous or --build. The settings are in config/config.yaml" ;;
esac
docker info >/dev/null 2>&1 || fail "Docker is not running, or this user cannot use it"
[ -c /dev/kvm ] || fail "this machine has no /dev/kvm, and lambdas run in virtual machines"
for file in "$config_file" "$secret_file"; do
	# Docker makes a folder when it has to mount a file that is not there.
	[ ! -d "$file" ] || fail "$file is a folder. Remove it and start again"
done

# One at a time.
if command -v flock >/dev/null; then
	exec 9<"${BASH_SOURCE[0]}"
	flock --timeout 120 9 || fail "docker/run.sh is running already"
fi
parts="$( mktemp -d )"
watch_the_end
recover
if [ "${1:-}" = previous ]; then
	go_to_previous
	exit 0
fi

commit="$( git rev-parse --short HEAD 2>/dev/null || echo unknown )"
was_shipped=false
if use_shipped; then
	was_shipped=true
	# Also those of a push that did not go live, or each such push would leave the disk fuller.
	forget_shipped
	echo "Using the images that were sent for commit $commit. Nothing is built here"
elif [ "${1:-}" != --build ] && [ ! -t 0 ]; then
	fail "no images were sent for commit $commit. Run docker/ship.sh where it was made, or docker/run.sh --build here. Nothing was changed"
else
	echo "Building commit $commit"
	build_host "$image:next" "$commit"
	build_examples "$image:tests" "$commit"
fi
try_examples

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
	# The folders of the runner and the list of networks can be there before the first start
	# has worked.
	if ls -A /data | grep -qvxE "link|vm|networks|sites" && [ ! -e /data/host.db ]; then exit 3; fi
	find /data -path /data/vm -prune -o -exec chown -h "$1:$1" {} + && chmod 700 /data' sh "$container_user" \
	|| fail "$data_dir holds something else, or cannot be handed to the container's user"
as_root -v "$config_file:/config.yaml" -v "$secret_file:/secret.key" "$image:next" -c '
	chgrp "$1" /config.yaml /secret.key && chmod 660 /config.yaml && chmod 640 /secret.key' sh "$container_user" \
	|| fail "the container's user cannot be allowed to use the files in config/"

# What this machine is part of. No lambda reaches that, whatever it is allowed to reach, and the
# container cannot see it by itself.
networks="$( ip -o addr show scope global 2>/dev/null | awk '{ print $4 }' || true )"
as_root -v "$data_dir:/data" "$image:next" -c '
	echo "$2" > /data/networks && chown "$1:$1" /data/networks && chmod 600 /data/networks' \
	sh "$container_user" "$networks" || fail "the networks of this machine cannot be written to $data_dir"

make_runner_folders "$image:next" "$data_dir" || fail "the runner has no folder in $data_dir"

# The runner. Its parts are in a folder of their own, because all of that folder goes
# to the build.
if [ "$was_shipped" = false ]; then
	get_parts "$image:next" "$data_dir/vm" "$parts"
	build_runner runner "$parts" "$runner:next" "$commit"
fi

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

# The new containers, both from the same commit.
root="$( docker info --format '{{.DockerRootDir}}' )"
free="$( df -Pk "$data_dir" "$root" 2>/dev/null | awk 'NR > 1 { print $4 * 1024 }' | sort -n | head -n 1 )"
if [ "${free%.*}" -lt "$updating_free" ]; then
	docker image rm "$image:next" "$runner:next" >/dev/null 2>&1 || true
	fail "only $(( free / 1000000 )) MB of the disk are free, and updating.free says $(( updating_free / 1000000 )). Nothing was changed"
fi
stamp="$commit-$( date +%s )"
take_the_place

# The images are named by what they are now.
for one in "$image" "$runner"; do
	docker tag "$one:next" "$one:latest"
	docker image rm "$one:next" >/dev/null
done

# The site server. It is not a part of the swap above, so the sites stay up whatever happens to an
# update of the host. It is replaced only if its program, its settings or its folder changed.
put_sites() {
	local live wanted taken
	live="$( make_sites_folder "$image:latest" "$data_dir" )" || fail "the site server has no folder"
	[ "$was_shipped" = true ] || build_sites "$sites:next" || fail "the site server could not be built"
	# Not its ID, which can be another one after each build, also of the same.
	wanted="$( docker image inspect --format '{{.RootFS.Layers}} {{json .Config}}' "$sites:next" | sha256sum )"
	wanted="${wanted%% *} $live $docker_bind_address:$sites_port"
	wanted="$wanted $sites_memory $sites_cpus $sites_speed $sites_requests"
	if [ "$( inspect '{{index .Config.Labels "settings"}} {{.State.Running}}' "$sites" )" = "$wanted true" ]; then
		return
	fi
	taken="$( docker ps --filter "publish=$sites_port" --format '{{.Names}}' | grep -vx "$sites" || true )"
	[ -z "$taken" ] || fail "port $sites_port is taken by the container $taken"
	make_sites_network "$sites" || fail "the network $sites could not be made"
	docker rm --force "$sites-old" >/dev/null 2>&1 || true
	if is_there "$sites"; then
		docker rename "$sites" "$sites-old"
		docker stop "$sites-old" >/dev/null
	fi
	if start_sites "$sites" "$sites:next" "$data_dir" "$sites" "$docker_bind_address:$sites_port" \
		"$sites_memory" "$sites_cpus" "$sites_speed" "$sites_requests" "$wanted" \
		&& ( wait_until_healthy "$sites" ); then
		docker rm "$sites-old" >/dev/null 2>&1 || true
		docker tag "$sites:next" "$sites:latest"
		echo "The site server is new, on $docker_bind_address:$sites_port"
		return
	fi
	docker rm --force "$sites" >/dev/null 2>&1 || true
	if is_there "$sites-old"; then
		docker rename "$sites-old" "$sites" && docker start "$sites" >/dev/null
	fi
	fail "the new site server does not work, so the one before is back if there was one"
}
( put_sites ) || echo "The host is fine, but its public sites need a look" >&2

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
