#!/usr/bin/env bash
# Check that the three running containers have every limit and lock they should have,
# as listed in PLAN/steps/1.md under "How it stays out of the way" and in
# PLAN/steps/3.md under "Two containers".
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
source docker/lib.sh

for name in "$container" "$runner" "$sites"; do
	[ "$( inspect '{{.State.Running}}' "$name" )" = true ] || fail "$name is not running"
done
settings="$( docker/host.sh config shell )"
eval "$settings"

wrong=0
# check <what> <what it must be> <docker's name for it>
check() {
	local found
	found="$( inspect "$3" "$now" )"
	if [ "$found" = "$2" ]; then
		echo "ok     $1: $found"
	else
		echo "WRONG  $1: $found, and it must be $2"
		wrong=1
	fi
}
# try <what> <command in the container that must work>
try() {
	if docker exec "$now" sh -c "$2" >/dev/null 2>&1; then
		echo "ok     $1"
	else
		echo "WRONG  $1"
		wrong=1
	fi
}

now="$container"
echo "$now"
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
# It writes the repos and apps that are added into its settings.
check "writes its data" true '{{range .Mounts}}{{if eq .Destination "/app/data"}}{{.RW}}{{end}}{{end}}'
check "writes its settings" true '{{range .Mounts}}{{if eq .Destination "/app/config/config.yaml"}}{{.RW}}{{end}}{{end}}'
check "writes its key" false '{{range .Mounts}}{{if eq .Destination "/app/config/secret.key"}}{{.RW}}{{end}}{{end}}'
clock=0
[ ! -f /etc/localtime ] || clock=1
check "number of mounts" "$(( 3 + clock ))" '{{len .Mounts}}'
check "starts again by itself" unless-stopped '{{.HostConfig.RestartPolicy.Name}}'

# What the settings above are for, tried from the inside.
try "the program cannot be changed" '! touch /app/host'
try "the key cannot be changed" '! touch /app/config/secret.key'
try "nothing else can be put beside the settings" '! touch /app/config/.check'
try "the data can be written" 'touch /app/data/.check && rm /app/data/.check'
try "no Docker socket" '! test -e /var/run/docker.sock'
try "no /dev/kvm" '! test -e /dev/kvm'
try "nothing that could run a lambda" '! command -v python3 && ! command -v node'
try "the disks of the virtual machines cannot be read" '! ls /app/data/vm'
try "the runner's socket is there" 'test -S /app/data/link/runner.sock'

now="$runner"
echo
echo "$now"
memory="$(( sandboxes_memory + 1000000000 ))"
check "health" healthy '{{.State.Health.Status}}'
check "user" "$runner_user:$runner_user" '{{.Config.User}}'
check "groups" "[$( stat -c %g /dev/kvm ) $container_user]" '{{.HostConfig.GroupAdd}}'
check "memory" "$memory" '{{.HostConfig.Memory}}'
check "memory with swap" "$memory" '{{.HostConfig.MemorySwap}}'
check "processors" "${sandboxes_cpu}000000000" '{{.HostConfig.NanoCpus}}'
check "processor weight" 256 '{{.HostConfig.CpuShares}}'
check "processes" 1024 '{{.HostConfig.PidsLimit}}'
check "goes first when memory runs out" 500 '{{.HostConfig.OomScoreAdj}}'
check "read-only" true '{{.HostConfig.ReadonlyRootfs}}'
check "init" true '{{.HostConfig.Init}}'
check "privileged" false '{{.HostConfig.Privileged}}'
check "capabilities dropped" '[ALL]' '{{.HostConfig.CapDrop}}'
check "capabilities added" '[]' '{{.HostConfig.CapAdd}}'
check "security" '[no-new-privileges:true]' '{{.HostConfig.SecurityOpt}}'
check "devices" "/dev/kvm " '{{range .HostConfig.Devices}}{{.PathOnHost}} {{end}}'
check "temporary files" "map[/tmp:$runner_tmp]" '{{.HostConfig.Tmpfs}}'
check "log" 'map[max-file:3 max-size:10m]' '{{.HostConfig.LogConfig.Config}}'
check "starts again by itself" unless-stopped '{{.HostConfig.RestartPolicy.Name}}'
check "network" none '{{.HostConfig.NetworkMode}}'
check "published" 0 '{{len .HostConfig.PortBindings}}'
check "number of mounts" 2 '{{len .Mounts}}'
try "nothing but the loopback address" 'test "$( ls /sys/class/net )" = lo'
try "the program cannot be changed" '! touch /app/runner && ! touch /app/parts/vmlinux'
try "its two folders can be written" 'touch /link/.check /vm/.check && rm /link/.check /vm/.check'
try "no data of the host" '! ls / /link /vm | grep -E "host.db|secret|config|instances"'
try "no Docker socket" '! test -e /var/run/docker.sock'
host_commit="$( docker exec "$container" /app/host version )"
try "the same commit as the host, $host_commit" "test \"\$( /app/runner version )\" = $host_commit"

now="$sites"
echo
echo "$now"
cpus="$( awk -v cpus="$sites_cpus" 'BEGIN { printf "%.0f", cpus * 1e9 }' )"
check "health" healthy '{{.State.Health.Status}}'
check "user" 10003:10003 '{{.Config.User}}'
check "memory" "$sites_memory" '{{.HostConfig.Memory}}'
check "memory with swap" "$sites_memory" '{{.HostConfig.MemorySwap}}'
check "processors" "$cpus" '{{.HostConfig.NanoCpus}}'
check "processes" 64 '{{.HostConfig.PidsLimit}}'
check "read-only" true '{{.HostConfig.ReadonlyRootfs}}'
check "privileged" false '{{.HostConfig.Privileged}}'
check "capabilities dropped" '[ALL]' '{{.HostConfig.CapDrop}}'
check "capabilities added" '[]' '{{.HostConfig.CapAdd}}'
check "security" '[no-new-privileges:true]' '{{.HostConfig.SecurityOpt}}'
check "devices" 0 '{{len .HostConfig.Devices}}'
check "log" 'map[max-file:3 max-size:10m]' '{{.HostConfig.LogConfig.Config}}'
check "starts again by itself" unless-stopped '{{.HostConfig.RestartPolicy.Name}}'
check "networks" "$sites " '{{range $name, $_ := .NetworkSettings.Networks}}{{$name}} {{end}}'
check "published" "7364/tcp $docker_bind_address:$sites_port " \
	'{{range $inside, $all := .HostConfig.PortBindings}}{{$inside}} {{range $all}}{{.HostIp}}:{{.HostPort}} {{end}}{{end}}'
check "sees one folder" "/live false " '{{range .Mounts}}{{.Destination}} {{.RW}} {{end}}'
if docker logs "$sites" 2>&1 | grep -q 'without a wall'; then
	echo "WRONG  it has no wall"
	wrong=1
else
	echo "ok     it has a wall"
fi
way_out="$( docker network inspect --format '{{index .Options "com.docker.network.bridge.enable_ip_masquerade"}}' "$sites" )"
if [ "$way_out" = false ]; then
	echo "ok     its network has no way out"
else
	echo "WRONG  its network has a way out"
	wrong=1
fi
beside="$( docker network inspect --format '{{index .Options "com.docker.network.bridge.enable_icc"}}' "$sites" )"
if [ "$beside" = false ]; then
	echo "ok     nothing else in its network can be reached"
else
	echo "WRONG  its network lets containers reach each other"
	wrong=1
fi

[ "$wrong" = 0 ] || fail "the lines with WRONG above"
