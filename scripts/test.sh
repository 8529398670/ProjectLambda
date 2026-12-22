#!/usr/bin/env bash
# Check the format, look for mistakes in this machine's build and in the
# container's, and run every test.
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )/.."

cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --features container -- -D warnings
cargo test --locked
