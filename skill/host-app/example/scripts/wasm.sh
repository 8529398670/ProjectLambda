#!/usr/bin/env bash
# Build the lambdas in Rust that run as WebAssembly. Each has its source in its folder, and gets a
# main.wasm beside it, which is committed: the host never builds it.
#
#   scripts/wasm.sh              the ones whose source has changed
#   scripts/wasm.sh <name> ...   these
#
# The compiler is in an image with a fixed version, so it needs Docker and nothing else.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."
here="$PWD"
host="${PROJECT_LAMBDA:-$( dirname "$here" )/ProjectLambda}"
[ -x "$host/scripts/run.sh" ] || { echo "error: there is no ProjectLambda in $host" >&2; exit 1; }
# The version is a part of the name, so another one is built with its own image.
rust=1.99
image="projectlambda-wasm:$rust"

built_from() {
	"$host/scripts/run.sh" built-from "$here" "lambdas/$1"
}

names=( "$@" )
if [ $# = 0 ]; then
	for folder in lambdas/*/; do
		name="$( basename "$folder" )"
		[ -f "$folder/Cargo.toml" ] && [ ! -f "$folder/Dockerfile" ] || continue
		if [ -f "$folder/main.wasm" ] && [ "$( built_from "$name" )" = "$( cat "$folder/main.wasm.from" 2>/dev/null )" ]; then
			continue
		fi
		names+=( "$name" )
	done
fi
[ "${#names[@]}" -gt 0 ] || { echo "Every main.wasm is the one of its source"; exit; }

docker build --quiet --tag "$image" - >/dev/null <<END
FROM rust:$rust-alpine3.24
RUN rustup target add wasm32-wasip1
END
out="$( mktemp -d )"
trap 'rm -rf "$out"' EXIT
for name in "${names[@]}"; do
	folder="lambdas/$name"
	[ -f "$folder/Cargo.toml" ] || { echo "error: $folder has no Cargo.toml" >&2; exit 1; }
	[ -f "$folder/Cargo.lock" ] || ( cd "$folder" && cargo generate-lockfile )
	# The paths in the program are those of the image, so it is the same on every machine. It comes
	# on stdout, because not every folder here can be written from there.
	docker run --rm --volume "$here:/repo:ro" \
		--volume projectlambda-wasm-crates:/usr/local/cargo/registry \
		--workdir "/repo/$folder" "$image" sh -c \
		'cargo build --quiet --release --locked --target wasm32-wasip1 --target-dir /tmp/target &&
		cat /tmp/target/wasm32-wasip1/release/main.wasm' >"$out/main.wasm"
	cp "$out/main.wasm" "$folder/main.wasm"
	built_from "$name" >"$out/from"
	cp "$out/from" "$folder/main.wasm.from"
	echo "$folder/main.wasm: $(( $( wc -c <"$folder/main.wasm" ) / 1000 )) KB"
done
