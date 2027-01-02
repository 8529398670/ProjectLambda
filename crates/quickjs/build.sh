#!/usr/bin/env bash
# Make quickjs.wasm again, after a change in this folder. It needs only Docker. The file is
# committed together with the hash of what it was made from, which a test of crates/wasm compares.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )"

[ -f Cargo.lock ] || cargo generate-lockfile
docker build --output type=local,dest=. .
cat .cargo/config.toml Cargo.lock Cargo.toml Dockerfile src/host.js src/main.rs \
	| shasum -a 256 | cut -d ' ' -f 1 >quickjs.wasm.from
ls -l quickjs.wasm
