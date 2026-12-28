#!/usr/bin/env bash
# Adds the icon of the host to the home screen of a simulated iPhone and opens it. The
# simulator is made for this and thrown away, and it opens no window. It needs a Mac with
# Xcode. On one with an Intel processor, Safari in the simulator crashes on WebAssembly.
#
#   tests/iphone/run.sh [folder for the pictures]
set -euo pipefail
cd "$( dirname "${BASH_SOURCE[0]}" )"

if [ "$( uname -m )" != arm64 ]; then
	echo "error: this needs a Mac with an Apple processor" >&2
	exit 1
fi
work="$( mktemp -d )"
shots="${1:-$work/pictures}"
mkdir -p "$shots"
host=
phone=
finish() {
	[ -z "$host" ] || { kill "$host" && wait "$host"; } || true
	[ -z "$phone" ] || { xcrun simctl shutdown "$phone"; xcrun simctl delete "$phone"; } || true
	rm -rf "$work"
}
trap finish EXIT

node host.js "$work/link" &
host=$!
until [ -s "$work/link" ]; do
	kill -0 "$host"
	sleep 1
done
runtime="$( xcrun simctl list runtimes | sed -n 's/^iOS .* - //p' | tail -1 )"
phone="$( xcrun simctl create host-tests com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro "$runtime" )"
xcrun simctl boot "$phone"
xcrun simctl bootstatus "$phone" >/dev/null
TEST_RUNNER_LINK="$( cat "$work/link" )" TEST_RUNNER_SHOTS="$shots" xcodebuild test -quiet \
	-project Icon.xcodeproj -scheme Icon -destination "id=$phone" -derivedDataPath "$work/build"
echo "The icon opens the host and stays signed in"
