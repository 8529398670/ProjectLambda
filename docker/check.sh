#!/usr/bin/env bash
# Check that the running container has every limit and lock it should have, as
# listed in PLAN/steps/1.md under "How it stays out of the way".
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

[ "$( inspect '{{.State.Running}}' )" = true ] || fail "the host is not running"
settings="$( docker/host.sh config shell )"
eval "$settings"

wrong=0
# check <what> <what it must be> <docker's name for it>
check() {
	local found
	found="$( inspect "$3" )"
	if [ "$found" = "$2" ]; then
		echo "ok     $1: $found"
	else
		echo "WRONG  $1: $found, and it must be $2"
		wrong=1
	fi
}
# try <what> <command in the container that must work>
try() {
	if docker exec "$container" sh -c "$2" >/dev/null 2>&1; then
		echo "ok     $1"
	else
		echo "WRONG  $1"
		wrong=1
	fi
}

cpus="$( awk -v cpus="$docker_cpus" 'BEGIN { printf "%.0f", cpus * 1e9 }' )"
check "health" healthy '{{.State.Health.Status}}'
check "user" "$container_user:$container_user" '{{.Config.User}}'
check "memory" "$docker_memory" '{{.HostConfig.Memory}}'
check "memory with swap" "$docker_memory" '{{.HostConfig.MemorySwap}}'
check "processors" "$cpus" '{{.HostConfig.NanoCpus}}'
check "processor weight" 512 '{{.HostConfig.CpuShares}}'
check "processes" "$docker_pids" '{{.HostConfig.PidsLimit}}'
check "read-only" true '{{.HostConfig.ReadonlyRootfs}}'
check "init" true '{{.HostConfig.Init}}'
check "privileged" false '{{.HostConfig.Privileged}}'
check "capabilities dropped" '[ALL]' '{{.HostConfig.CapDrop}}'
check "capabilities added" '[]' '{{.HostConfig.CapAdd}}'
check "security" '[no-new-privileges:true]' '{{.HostConfig.SecurityOpt}}'
check "devices" 0 '{{len .HostConfig.Devices}}'
check "temporary files" 'map[/tmp:rw,noexec,nosuid,nodev,size=64m]' '{{.HostConfig.Tmpfs}}'
check "log" 'map[max-file:3 max-size:10m]' '{{.HostConfig.LogConfig.Config}}'
check "networks" "$docker_network " '{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}'
check "gateway" "$docker_gateway" '{{range .NetworkSettings.Networks}}{{.Gateway}}{{end}}'
check "published" "$port/tcp $docker_bind_address:$port " \
	'{{range $inside, $all := .HostConfig.PortBindings}}{{$inside}} {{range $all}}{{.HostIp}}:{{.HostPort}} {{end}}{{end}}'
check "mounts that can be written" "/app/data " \
	'{{range .Mounts}}{{if .RW}}{{.Destination}} {{end}}{{end}}'
check "number of mounts" 3 '{{len .Mounts}}'

# What the settings above are for, tried from the inside.
try "the program cannot be changed" '! touch /app/host'
try "the settings cannot be changed" '! touch /app/config/config.yaml'
try "the data can be written" 'touch /app/data/.check && rm /app/data/.check'
try "no Docker socket" '! test -e /var/run/docker.sock'
try "no /dev/kvm" '! test -e /dev/kvm'
try "Python is there" 'python3 --version'

[ "$wrong" = 0 ] || fail "the lines with WRONG above"
