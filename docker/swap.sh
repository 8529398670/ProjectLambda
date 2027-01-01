# How docker/run.sh puts two containers in the place of two others. It is sourced after lib.sh.
#
# As long as the new ones have not shown that they work, the ones before are there with the
# ending -old, stopped. So whatever happens, their names say how far it was:
#
#   -old is there, the new host was not opened     the old ones come back
#   -old is there, the new host was opened         the old ones become -previous
#   none is there                                  nothing was changed yet, or all is done
#
# The host writes the stamp of its container into its data folder when it is opened.

# What the end of the script has to put right: swapping, opened or nothing.
stage=
# Why the new version did not work.
why="the new version did not start"
# Of the container that this run makes.
stamp=none

watch_the_end() {
	trap at_the_end EXIT
	trap 'why="docker/run.sh was ended in the middle"; exit 1' HUP INT TERM
}

at_the_end() {
	local code=$?
	trap - EXIT
	trap '' HUP INT TERM
	# As much as possible is put right, whatever fails.
	set +e
	rm -rf "$parts"
	case "$stage" in
		swapping)
			if { is_there "$container-old" || is_new "$container"; } && was_opened; then
				finish
			elif is_there "$container-old" || is_there "$runner-old" || is_new "$container" || is_new "$runner"; then
				# What a lambda wrote is left out.
				! is_new "$container" || why+="
$( docker logs --tail 40 "$container" 2>&1 | grep -vF '[lambda]' )"
				undo
				tell_why
			else
				start_again
			fi
			;;
		opened) finish ;;
	esac
	exit "$code"
}

broken() {
	why="$*"
	fail "$*"
}

is_healthy() { # <container>
	[ "$( inspect '{{.State.Running}} {{.State.Health.Status}}' "$1" )" = "true healthy" ]
}

stamp_of() { # <container>
	inspect '{{index .Config.Labels "stamp"}}' "$1"
}

# The folder that a host's container has its data in.
data_of() { # <container>
	inspect '{{range .Mounts}}{{if eq .Destination "/app/data"}}{{.Source}}{{end}}{{end}}' "$1"
}

# Whether a container was never opened. Those that were start again by themselves.
is_new() { # <container>
	[ "$( inspect '{{.HostConfig.RestartPolicy.Name}}' "$1" )" = no ]
}

# Whether the host in the main container was opened. One of a version that knows nothing of this
# is always open.
was_opened() {
	local own
	own="$( stamp_of "$container" )"
	[ -n "$own" ] || return 1
	[ "$( as_root -v "$( data_of "$container" ):/data:ro" "$( inspect '{{.Image}}' )" \
		-c 'cat /data/opened 2>/dev/null' )" = "$own" ]
}

# Puts right what a run has left that was ended in the middle.
recover() {
	if is_there "$container-old" || is_there "$runner-old"; then
		if is_there "$container" && was_opened; then
			echo "The last run was cut short after the new version was open"
			finish
		else
			echo "The last run was cut short, so the version before comes back first"
			undo
		fi
	fi
	start_again
}

# Starts what is there, and lets everyone in again who was kept out for an update that does not
# come.
start_again() {
	local one
	for one in "$runner" "$container"; do
		if is_there "$one" && [ "$( inspect '{{.State.Running}}' "$one" )" != true ]; then
			docker start "$one" >/dev/null || true
		fi
	done
	knows "$container" stop-soon || return 0
	docker exec "$container" /app/host open >/dev/null 2>&1 \
		|| docker restart "$container" >/dev/null 2>&1 || true
}

# Brings the old containers back. It can be cut short after each line, and the next run begins
# at the first one again. That is why the host comes last: it says that something is to do.
undo() {
	echo "Going back to the version before" >&2
	if is_there "$container-old" || is_there "$runner-old" || is_new "$container"; then
		put_away "$container"
	fi
	if is_there "$runner-old"; then
		put_away "$runner"
		docker rename "$runner-old" "$runner"
	elif is_new "$runner"; then
		put_away "$runner"
	fi
	! is_there "$runner" || docker start "$runner" >/dev/null
	! is_there "$container-old" || docker rename "$container-old" "$container"
	! is_there "$container" || docker start "$container" >/dev/null
	docker image rm "$image:next" "$runner:next" >/dev/null 2>&1 || true
}

# Removes a container that did not work, unless it is the one from before, which was only tried.
put_away() { # <container>
	if ! is_there "$1"; then
		return 0
	elif is_new "$1" || is_there "$1-previous"; then
		docker rm --force "$1" >/dev/null
	else
		docker stop "$1" >/dev/null
		docker rename "$1" "$1-previous"
	fi
}

# The owner sees it on the host's own screen.
tell_why() {
	for _ in $( seq 60 ); do
		! is_healthy "$container" || break
		sleep 0.5
	done
	! knows "$container" went-back || docker exec --interactive "$container" /app/host went-back <<<"$why" >/dev/null || true
}

# The new ones stay, and the ones before are kept for docker/run.sh previous.
finish() {
	local one old
	for one in "$runner" "$container"; do
		docker update --restart unless-stopped "$one" >/dev/null
	done
	for one in "$runner" "$container"; do
		is_there "$one-old" || continue
		old="$( inspect '{{.Image}}' "$one-previous" )"
		! is_there "$one-previous" || docker rm --force "$one-previous" >/dev/null
		docker tag "$( inspect '{{.Image}}' "$one-old" )" "$one:previous"
		docker rename "$one-old" "$one-previous"
		# The one that it had is of no use any more, unless another container has it.
		[ -z "$old" ] || docker image rm "$old" >/dev/null 2>&1 || true
	done
	stage=
}

# Answers every example of the contract in the new version, with nothing but its own memory.
try_examples() {
	local said code=0
	# Lambdas start from its memory, and end with their children.
	said="$( docker run --rm --init --network none --read-only --cap-drop ALL \
		--security-opt no-new-privileges:true --memory 2g \
		--tmpfs /tmp:rw,exec,nosuid,nodev,size=1g "$image:tests" web::tests::contract 2>&1 )" || code=$?
	docker image rm "$image:tests" >/dev/null
	if [ "$code" != 0 ] || ! grep -q "^test result: ok. [1-9]" <<<"$said"; then
		tail -n 30 <<<"$said" >&2
		fail "this version does not answer every example in tests/contract. Nothing was changed"
	fi
}

# Has the old host save everything and let everyone finish. An older one, or one that is broken,
# only gets the time that Docker gives it.
#
#   let_it_end [without a copy]
let_it_end() {
	stage=swapping
	is_there "$container" || return 0
	if is_healthy "$container" && knows "$container" stop-soon; then
		[ $# -gt 0 ] || docker exec "$container" /app/host backup local \
			|| fail "there is no copy of the data, so nothing was changed"
		docker exec "$container" /app/host stop-soon
		docker exec "$container" /app/host close >/dev/null
	fi
	docker stop "$container" >/dev/null
	docker rename "$container" "$container-old"
}

# Sees whether the two new containers work, and opens the host.
open_it() {
	wait_until_healthy "$runner"
	wait_until_healthy "$container"
	# One from before all this is open already.
	if knows "$container" try-live; then
		timeout "$updating_check" docker exec "$container" /app/host try-live \
			|| broken "the new version does not work, or needs more than $updating_check s to show it"
		docker exec "$container" /app/host open >/dev/null || broken "the new version could not be opened"
	fi
	stage=opened
	finish
}

take_the_place() {
	let_it_end
	if is_there "$runner"; then
		docker stop "$runner" >/dev/null
		docker rename "$runner" "$runner-old"
	fi
	# They start again by themselves only once they were opened. What the runner itself and
	# Firecracker need comes on top.
	start_runner "$runner" "$runner:next" "$data_dir" \
		"$(( sandboxes_memory + 1000000000 ))" "$sandboxes_cpu" no
	wait_until_healthy "$runner"
	start_host
	open_it
}

go_to_previous() {
	if ! is_there "$container-previous" || ! is_there "$runner-previous"; then
		fail "there is no version before this one"
	fi
	settings="$( docker exec "$container" /app/host config shell )" || fail "the host does not run"
	eval "$settings"
	updating_check="${updating_check:-60}"
	# The version before could not go on with a move, and would show docs that have not arrived.
	if knows "$container" "carry list"; then
		local moves
		moves="$( docker exec "$container" /app/host carry list )" || fail "the host does not say whether somebody is being moved"
		moves="$( grep -v '^in_line ' <<<"$moves" || true )"
		[ -z "$moves" ] || fail "somebody is being moved to another instance, and the version before cannot go on with that. Wait until it is done, or stop it on their page: $moves"
	fi
	# The copy from before the last update stays, because that update can be what has to be undone.
	let_it_end without
	docker stop "$runner" >/dev/null
	docker rename "$runner" "$runner-old"
	docker rename "$runner-previous" "$runner"
	docker start "$runner" >/dev/null
	docker rename "$container-previous" "$container"
	wait_until_healthy "$runner"
	docker start "$container" >/dev/null
	open_it
	for one in "$image" "$runner"; do
		docker tag "$( inspect '{{.Image}}' "$one" )" "$one:latest"
	done
	echo "The version before is up again: $( docker exec "$container" /app/host version )"
	echo "The next docker/run.sh starts the newest one again"
}

start_host() {
	# The host writes the repos that are added into the settings. It builds images again at
	# night, by the clock of this machine.
	local clock=()
	[ ! -f /etc/localtime ] || clock=( --volume "$( readlink -f /etc/localtime ):/etc/localtime:ro" )
	docker run --detach \
		--name "$container" \
		--label "stamp=$stamp" \
		--restart no \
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
		"$image:next" serve --closed "$stamp" >/dev/null
}
