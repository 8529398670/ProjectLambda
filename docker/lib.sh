# What the scripts in docker/ share. It is sourced from the project's own folder.

container=projectlambda
image=projectlambda
# The user in the image, which owns the data folder.
container_user=10001

# The container of the virtual machines.
runner=projectlambda-runner
runner_user=10002
runner_tmp=rw,noexec,nosuid,nodev,size=64m,uid=$runner_user,gid=$runner_user,mode=700

# The container that hands out the public sites, and its network.
sites=projectlambda-sites

# What docker/ship.sh sent from another machine: one image of each kind, named by the commit that
# all of them were built from.
shipped=projectlambda-shipped
kinds="host tests runner sites"

config_file="$PWD/config/config.yaml"
secret_file="$PWD/config/secret.key"

fail() {
	echo "error: $*" >&2
	exit 1
}

# Runs the host's binary in a container that can do nothing but read or write
# what is mounted, as the user who runs the script.
#
#   run_once <docker options> -- <what the host gets>
run_once() {
	local options=()
	while [ "$1" != "--" ]; do
		options+=( "$1" )
		shift
	done
	shift
	docker run --rm --network none --read-only --cap-drop ALL \
		--security-opt no-new-privileges:true --user "$( id -u ):$( id -g )" \
		"${options[@]}" "$image:next" "$@"
}

# Whether the host in a container knows a command. Older ones know fewer.
knows() { # <container> <command>
	local all
	all="$( docker exec "$1" /app/host help 2>/dev/null || true )"
	[[ "$all" = *"$2"* ]]
}

is_there() { # <container>
	[ -n "$( inspect '{{.Id}}' "$1" )" ]
}

# Runs a shell command as root, with only what is mounted.
#
#   as_root <docker options> <image> -c <command> sh <its arguments>
as_root() {
	docker run --rm --network none --user 0:0 --entrypoint sh "$@"
}

# Prints one thing about the host's container or another one, and nothing if there
# is none.
inspect() {
	docker container inspect --format "$1" "${2:-$container}" 2>/dev/null || true
}

# Gets the parts of the runner that are not built here into a folder, and checks
# every one. They are kept in the runner's own folder, where only root and the
# runner can look, so they come and go through a container.
#
#   get_parts <an image with a shell> <the runner's folder> <where they go>
get_parts() {
	local name url sum
	while read -r name url sum; do
		if as_root -v "$2:/vm:ro" "$1" -c 'cat "/vm/parts/$1"' sh "$name" >"$3/$name" 2>/dev/null \
			&& is_right "$3/$name" "$sum"; then
			continue
		fi
		download "$name" "$url" "$sum" "$3"
		as_root -i -v "$2:/vm" "$1" -c 'mkdir -p /vm/parts && cat >"/vm/parts/$1"' sh "$name" \
			<"$3/$name" || fail "$name could not be kept in $2"
	done < <( list_parts )
}

# The same for a machine that only builds, where they stay in the folder.
get_parts_here() { # <folder>
	local name url sum
	mkdir -p "$1"
	while read -r name url sum; do
		is_right "$1/$name" "$sum" || download "$name" "$url" "$sum" "$1"
	done < <( list_parts )
}

# The name, the address and the sum of each.
list_parts() {
	source docker/runner-versions.sh
	echo "$firecracker_file $firecracker_url $firecracker_sha256"
	echo "$kernel_file $kernel_url $kernel_sha256"
}

download() { # <name> <address> <sum> <folder>
	echo "Downloading $1"
	curl --fail --silent --show-error --location --proto '=https' --max-time 300 \
		--output "$4/$1.new" "$2" || fail "$1 could not be downloaded from $2"
	is_right "$4/$1.new" "$3" || fail "$1 is not the file that docker/runner-versions.sh means"
	mv "$4/$1.new" "$4/$1"
}

is_right() { # <file> <sum>
	local sums=( sha256sum )
	command -v sha256sum >/dev/null || sums=( shasum -a 256 )
	[ -f "$1" ] && [ "$( "${sums[@]}" "$1" | cut -d ' ' -f 1 )" = "$2" ]
}

# Tags the images that were sent for this commit as those of the next version, and says no if one
# is missing. They have nothing in them that is not in the commit, so a folder with changes never
# uses them. What Git does not know is left out, because auto-deploy links the data into it.
use_shipped() {
	local full kind
	full="$( git rev-parse --verify --quiet HEAD 2>/dev/null )" || return 1
	[ -z "$( git status --porcelain --untracked-files=no 2>/dev/null )" ] || return 1
	for kind in $kinds; do
		docker image inspect "$shipped:$kind-$full" >/dev/null 2>&1 || return 1
	done
	docker tag "$shipped:host-$full" "$image:next"
	docker tag "$shipped:tests-$full" "$image:tests"
	docker tag "$shipped:runner-$full" "$runner:next"
	docker tag "$shipped:sites-$full" "$sites:next"
}

# Removes what was sent for commits before this one. What was sent later is for a push that comes
# next. It goes by the image of the host, as others can be the same for many commits.
forget_shipped() {
	local full tag kind
	full="$( git rev-parse --verify --quiet HEAD 2>/dev/null )" || return 0
	docker image inspect "$shipped:host-$full" >/dev/null 2>&1 || return 0
	docker image ls --filter "before=$shipped:host-$full" --format '{{.Tag}}' "$shipped" \
		| sed -n 's/^host-//p' | while read -r tag; do
		for kind in $kinds; do
			docker image rm "$shipped:$kind-$tag" >/dev/null 2>&1 || true
		done
	done
}

# Each of these builds one image from a folder with the code of this project. `jobs` can say how
# many processors a build uses.
build_host() { # <tag> <commit> [folder]
	docker build --file "${3:-.}/docker/Dockerfile" --build-arg "COMMIT=$2" \
		--build-arg "JOBS=${jobs:-2}" --tag "$1" "${3:-.}"
}

build_examples() { # <tag> <commit> [folder]
	docker build --file "${3:-.}/docker/Dockerfile" --target tests --build-context "test-files=${3:-.}/tests" \
		--build-arg "COMMIT=$2" --build-arg "JOBS=${jobs:-2}" --tag "$1" "${3:-.}"
}

# Gives the two folders that the runner uses to their users. The link belongs to the
# host, and the runner is in its group.
#
#   make_runner_folders <an image with a shell> <the data folder>
make_runner_folders() {
	as_root -v "$2:/data" "$1" -c '
		mkdir -p /data/link /data/vm \
			&& chown "$1:$1" /data/link && chmod 2770 /data/link \
			&& chown "$2:$2" /data/vm && chmod 700 /data/vm' sh "$container_user" "$runner_user"
}

build_runner() { # <target> <folder with the parts> <tag> <commit> [folder]
	docker build --file "${5:-.}/docker/runner.Dockerfile" --target "$1" --build-context "parts=$2" \
		--build-arg "COMMIT=$4" --build-arg "JOBS=${jobs:-2}" --tag "$3" "${5:-.}"
}

# Starts a runner. It has no network, no settings and no key, and it is the first to
# go when the machine runs out of memory.
#
#   start_runner <name> <image> <the data folder> <memory in bytes> <processors> [when it restarts]
start_runner() {
	docker run --detach \
		--name "$1" \
		--restart "${6:-unless-stopped}" \
		--stop-timeout 45 \
		--init \
		--network none \
		--device /dev/kvm \
		--group-add "$( stat -c %g /dev/kvm )" \
		--group-add "$container_user" \
		--volume "$3/link:/link" \
		--volume "$3/vm:/vm" \
		--read-only \
		--tmpfs "/tmp:$runner_tmp" \
		--cap-drop ALL \
		--security-opt no-new-privileges:true \
		--memory "$4" \
		--memory-swap "$4" \
		--cpus "$5" \
		--cpu-shares 256 \
		--pids-limit 1024 \
		--ulimit core=0 \
		--ulimit nofile=65536 \
		--oom-score-adj 500 \
		--log-opt max-size=10m \
		--log-opt max-file=3 \
		"$2" >/dev/null
}

build_sites() { # <tag> [folder]
	docker build --file "${2:-.}/docker/sites.Dockerfile" --build-arg "JOBS=${jobs:-2}" \
		--tag "$1" "${2:-.}/crates/sites"
}

# Makes the folder that the site server sees. It belongs to the host, and everybody can read it.
# Prints its number on the disk, because a container goes on seeing a folder that was replaced.
#
#   make_sites_folder <an image with a shell> <the data folder>
make_sites_folder() {
	as_root -v "$2:/data" "$1" -c '
		mkdir -p /data/sites/live/files \
			&& chown "$1:$1" /data/sites /data/sites/live /data/sites/live/files \
			&& chmod 700 /data/sites && chmod 755 /data/sites/live /data/sites/live/files \
			&& stat -c %i /data/sites/live' sh "$container_user"
}

# Its network has no way out. Docker lets nothing through that did not come in from outside.
make_sites_network() { # <name>
	docker network inspect "$1" >/dev/null 2>&1 \
		|| docker network create --driver bridge \
			--opt com.docker.network.bridge.enable_ip_masquerade=false \
			--opt com.docker.network.bridge.enable_icc=false "$1" >/dev/null
}

# Starts a site server. It sees one folder and can change nothing.
#
#   start_sites <name> <image> <the data folder> <network> <address:port> <memory in bytes>
#               <processors> <bytes a second> <requests a minute> [<a label>]
start_sites() {
	docker run --detach \
		--name "$1" \
		--label "settings=${10:-}" \
		--restart unless-stopped \
		--stop-timeout 15 \
		--network "$4" \
		--dns 127.0.0.1 \
		--publish "$5:7364" \
		--volume "$3/sites/live:/live:ro" \
		--read-only \
		--cap-drop ALL \
		--security-opt no-new-privileges:true \
		--memory "$6" \
		--memory-swap "$6" \
		--cpus "$7" \
		--cpu-shares 256 \
		--pids-limit 64 \
		--ulimit core=0 \
		--ulimit nofile=4096 \
		--oom-score-adj 300 \
		--log-opt max-size=10m \
		--log-opt max-file=3 \
		"$2" serve /live 0.0.0.0 7364 "$8" "$9" >/dev/null
}

wait_until_healthy() { # <container>
	local state
	for _ in $( seq 60 ); do
		state="$( inspect '{{.State.Status}} {{.RestartCount}}' "$1" )"
		[ "$state" = "running 0" ] || break
		[ "$( inspect '{{.State.Health.Status}}' "$1" )" != healthy ] || return 0
		sleep 0.5
	done
	docker logs --tail 40 "$1" >&2 || true
	fail "$1 does not answer. The end of its log is above"
}
