#!/usr/bin/env bash
# Build the runner and try it on this machine, which needs KVM and Docker.
#
# scripts/test.sh sandbox runs it. Everything it makes has names of its own, so the
# live containers are left alone, and all of it is removed at the end. The runner
# gets less than a live one, so that the machine's other work goes on: 3 GB and 2
# processors.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ -c /dev/kvm ] || fail "this machine has no /dev/kvm"
name=projectlambda-sandbox-test
helper=alpine:3.24
folder="$PWD/target/sandbox-test"

clean_up() {
	docker rm --force "$name" "$name-host" >/dev/null 2>&1 || true
	[ ! -d "$folder" ] || as_root -v "$folder:/all" "$helper" -c 'rm -rf /all/data' || true
	rm -rf "$folder"
	docker image rm "$name:runner" "$name:tests" "$name:lint" >/dev/null 2>&1 || true
}
trap clean_up EXIT
# What a run that was cut short has left.
clean_up

mkdir -p "$folder/data" "$folder/parts"
make_runner_folders "$helper" "$folder/data"
get_parts "$helper" "$folder/data/vm" "$folder/parts"
build_runner lint "$folder/parts" "$name:lint" test
build_runner tests "$folder/parts" "$name:tests" test
build_runner runner "$folder/parts" "$name:runner" test

start_runner "$name" "$name:runner" "$folder/data" 3000000000 2
wait_until_healthy "$name"
failed=0
# The tests see the runner's folder, but cannot change it.
timeout 170 docker run --rm --name "$name-host" --network none --read-only \
	--tmpfs "/tmp:rw,nosuid,nodev,size=64m,uid=$runner_user,gid=$runner_user" \
	--user "$runner_user:$runner_user" --group-add "$container_user" --cap-drop ALL \
	--volume "$folder/data/link:/link" --volume "$folder/data/vm:/vm:ro" "$name:tests" || failed=1
if [ "$failed" = 1 ]; then
	echo "The runner's log:"
	docker logs --tail 60 "$name"
	fail "the lines with WRONG above"
fi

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
