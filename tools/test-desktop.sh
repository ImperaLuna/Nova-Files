#!/usr/bin/env bash
# Gives a test run folders and a session of its own, so no test opens a file
# in an app of whoever runs it, or reads or writes their settings. nextest
# runs this once and hands every test the variables written to NEXTEST_ENV.
set -euo pipefail

own="$PWD/target/test-desktop"
rm -rf "$own"
mkdir -p "$own"/{data,config,state,cache}
mkdir -m 700 "$own/run"

cat >>"$NEXTEST_ENV" <<VARIABLES
XDG_DATA_HOME=$own/data
XDG_DATA_DIRS=$own/data
XDG_CONFIG_HOME=$own/config
XDG_CONFIG_DIRS=$own/config
XDG_STATE_HOME=$own/state
XDG_CACHE_HOME=$own/cache
XDG_RUNTIME_DIR=$own/run
DBUS_SESSION_BUS_ADDRESS=unix:path=$own/run/no-bus
WAYLAND_DISPLAY=
DISPLAY=
TERMINAL=
VARIABLES
