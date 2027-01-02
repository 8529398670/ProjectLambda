#!/usr/bin/env bash
# Build the runner and the host, and try both on this machine, which needs KVM and Docker.
#
# scripts/test.sh sandbox runs it. Everything it makes has names of its own, so the
# live containers are left alone, and all of it is removed at the end. The runner
# gets less than a live one, so that the machine's other work goes on: 3 GB and 2
# processors.
#
# It has seven parts, and does those that are named, or all:
#   machines     the runner by itself
#   builds       the runner with builds of images, which need no other site
#   host         the host's own tests of lambdas, with the runner
#   containers   both real containers together, and the wall around the site server
#   images       the same, with real builds of images over the network
#   packed       apps in containers of their own, with and without KVM, and without a network
#   deploy       the scripts in docker/, with containers and data of their own
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ -c /dev/kvm ] || fail "this machine has no /dev/kvm"
parts=" ${*:-machines builds host containers images packed deploy} "
for part in $parts; do
	case "$part" in
		machines | builds | host | containers | images | packed | deploy) ;;
		*) fail "there is no part $part. The parts are machines, builds, host, containers, images, packed and deploy" ;;
	esac
done
has() {
	[[ "$parts" = *" $1 "* ]]
}
name=projectlambda-sandbox-test
helper=alpine:3.24
folder="$PWD/target/sandbox-test"

clean_up() {
	docker rm --force "$name" "$name-host" "$name-real" "$name-real-one" >/dev/null 2>&1 || true
	docker volume rm "$name-real-one" >/dev/null 2>&1 || true
	docker network rm "$name-real-alone" >/dev/null 2>&1 || true
	[ ! -d "$folder" ] || as_root -v "$folder:/all" "$helper" -c 'rm -rf /all/data' || true
	rm -rf "$folder"
	docker image rm "$name:runner" "$name:tests" "$name:intruder" "$name:lint" "$name:host" "$name:host-tests" >/dev/null 2>&1 || true
}
trap clean_up EXIT
# What a run that was cut short has left.
clean_up

mkdir -p "$folder/data" "$folder/parts"
make_runner_folders "$helper" "$folder/data"
get_parts "$helper" "$folder/data/vm" "$folder/parts"
! has machines || build_runner lint "$folder/parts" "$name:lint" test
if has machines || has builds; then
	build_runner tests "$folder/parts" "$name:tests" test
fi
build_runner runner "$folder/parts" "$name:runner" test
! has machines || build_runner intruder "$folder/parts" "$name:intruder" test
build_host() { # <docker options>
	docker build --file docker/Dockerfile --build-context "test-files=tests" --build-arg COMMIT=test "$@" .
}
building=
if has host; then
	build_host --target tests --tag "$name:host-tests" &
	building=$!
fi
if has containers || has images || has packed; then
	build_host --tag "$name:host"
fi
[ -z "$building" ] || wait "$building"

if [ "$parts" != " deploy " ]; then
	start_runner "$name" "$name:runner" "$folder/data" 3000000000 2
	wait_until_healthy "$name"
fi
failed=0

# Runs the runner's own tests, all or a part of them.
try_runner() {
	# The tests see the runner's folder, but cannot change it.
	timeout 170 docker run --rm --name "$name-host" --network none --read-only \
		--tmpfs "/tmp:rw,nosuid,nodev,size=64m,uid=$runner_user,gid=$runner_user" \
		--user "$runner_user:$runner_user" --group-add "$container_user" --cap-drop ALL \
		--volume "$folder/data/link:/link" --volume "$folder/data/vm:/vm:ro" "$name:tests" "$@" || failed=1
	if [ "$failed" = 1 ]; then
		echo "The runner's log:"
		docker logs --tail 60 "$name"
		fail "the lines with WRONG above"
	fi
}

try_machines() {
	try_runner

	# A runner that is killed in the middle of its work leaves nothing for the next one.
	docker run --rm --interactive --name "$name-host" --network none --user "$runner_user:$runner_user" \
		--group-add "$container_user" --cap-drop ALL --volume "$folder/data/link:/link" \
		--entrypoint /app/runner "$name:tests" try /apps/tests/lambdas/greedy --scratch 50 \
		<<<$'secret\nmarker' >"$folder/said" 2>&1 &
	scratch() {
		as_root -v "$folder/data/vm:/vm:ro" "$helper" -c 'ls /vm/scratch | wc -l'
	}
	for _ in $( seq 20 ); do
		! grep -q 600000 "$folder/said" || break
		sleep 0.5
	done
	[ "$( scratch )" = 1 ] || fail "there is no scratch disk to leave behind: $( cat "$folder/said" )"
	docker kill "$name" >/dev/null
	wait || true
	[ "$( scratch )" = 1 ] || fail "the killed runner still cleaned up, so this shows nothing"
	docker start "$name" >/dev/null
	wait_until_healthy "$name"
	[ "$( scratch )" = 0 ] || fail "a scratch disk is left after the runner was killed"
	echo "ok     a killed runner leaves nothing for the next one"

	# The wall is what this part is about, so the runner has to say that it has it.
	docker logs "$name" 2>&1 | grep -q 'each sandbox gets a wall of its own' \
		|| fail "the runner has no wall: $( docker logs --tail 5 "$name" 2>&1 )"
	docker rm --force "$name" >/dev/null
	start_runner "$name" "$name:intruder" "$folder/data" 3000000000 2
	wait_until_healthy "$name"
	try_runner intruder
	docker rm --force "$name" >/dev/null
	start_runner "$name" "$name:runner" "$folder/data" 3000000000 2
	wait_until_healthy "$name"
}

try_host() {
	# The host's own tests of lambdas, with its side of the link.
	host_tests() {
		docker run --rm --name "$name-host" --network none --read-only \
			--tmpfs "/tmp:rw,nosuid,nodev,size=512m,uid=$container_user,gid=$container_user" \
			--cap-drop ALL --volume "$folder/data/link:/link" --env TEST_LINK=/link "$name:host-tests" "$@"
	}
	host_tests web::tests::lambdas web::tests::always web::tests::chains web::tests::accounts web::tests::contract web::tests::shell \
		|| failed=1
	if [ "$failed" = 1 ]; then
		echo "The runner's log:"
		docker logs --tail 60 "$name"
		fail "the failures above"
	fi

	host_tests --ignored a_lambda_that_asks_other_sites || fail "the way out"
	host_tests --ignored a_request_leaves_no_keys_in_memory || fail "keys in memory"

	# The runner is killed during a call, and comes back.
	host_tests --ignored a_runner_that_is_killed >"$folder/said" 2>&1 &
	waiting=$!
	link() {
		as_root -v "$folder/data/link:/link" "$helper" -c "$1"
	}
	for _ in $( seq 40 ); do
		! link 'test -e /link/kill-now' || break
		sleep 0.5
	done
	docker kill "$name" >/dev/null
	link 'rm /link/kill-now' || fail "the test did not get far: $( cat "$folder/said" )"
	docker start "$name" >/dev/null
	wait "$waiting" || fail "a call while the runner is killed: $( cat "$folder/said" )"
	echo "ok     a runner that is killed ends the calls, and the next one works"
}

# Runs a test with both real containers, from a host that knows nothing yet.
try_both() { # <file>
	as_root -v "$folder/data:/data" "$helper" -c 'cd /data
		for one in * .[!.]*; do case "$one" in link | vm) ;; *) rm -rf "$one" ;; esac; done
		chown "$1:$1" /data && chmod 700 /data' sh "$container_user"
	python3 "$1" "$name" "$folder/data"
}

! has machines || try_machines
! has builds || try_runner builds
! has host || try_host
if has containers; then
	try_both tests/container.py
	docker build --file docker/sites.Dockerfile --target tests crates/sites || fail "the site server"
	echo "ok     the site server is behind its wall"
fi
! has images || try_both tests/images.py
! has packed || try_both tests/packed.py
if has deploy; then
	# It has a runner of its own, and the machine has other work.
	docker rm --force "$name" >/dev/null 2>&1 || true
	python3 -u tests/deploy.py "$folder/deploy"
fi
