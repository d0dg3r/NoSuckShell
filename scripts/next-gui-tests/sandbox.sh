#!/usr/bin/env bash
# Run one command in an invisible desktop: headless sway with its own D-Bus and accessibility bus.
# Usage: sandbox.sh <command...>   TEST_TIMEOUT sets the limit in seconds (default 110).
# Temporary files are removed at the end. SHOTS names a directory that keeps the pictures of a failure.
set -u
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
XDG_RUNTIME_DIR=$(mktemp -d "${TMPDIR:-/tmp}/nss-gui.XXXXXX")
export HERE XDG_RUNTIME_DIR TMPDIR="$XDG_RUNTIME_DIR/tmp"
mkdir "$TMPDIR"
cleanup() {
  local status=$?
  if [ "$status" -ne 0 ] && [ -n "${SHOTS:-}" ]; then
    mkdir -p "$SHOTS" && find "$TMPDIR" -maxdepth 1 -name '*.png' -exec mv -t "$SHOTS" {} +
  fi
  # Desktop services can still have a mount here for a moment after the session has ended.
  for _ in $(seq 20); do
    for mount in doc gvfs; do
      mountpoint -q "$XDG_RUNTIME_DIR/$mount" && fusermount3 -uz "$XDG_RUNTIME_DIR/$mount"
    done
    rm -rf --one-file-system "$XDG_RUNTIME_DIR" && break
    sleep .1
  done 2>/dev/null
  exit "$status"
}
trap cleanup EXIT
unset WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE DBUS_SESSION_BUS_ADDRESS AT_SPI_BUS_ADDRESS SWAYSOCK
# dbus-broker needs systemd, which a private session bus does not have.
export ATSPI_DBUS_IMPLEMENTATION=dbus-daemon WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
# One thread per text recognition. Several tests run at once.
export OMP_THREAD_LIMIT=1 PYTHONDONTWRITEBYTECODE=1
export XDG_SESSION_TYPE=wayland PATH="$HERE/bin:$PATH" PYTHONPATH="$HERE/python"
timeout "${TEST_TIMEOUT:-110}" dbus-run-session -- bash -c '
  R=$XDG_RUNTIME_DIR
  sway -c "$HERE/sway.conf" >"$R/sway.log" 2>&1 & SWAY=$!
  trap "kill \$POINTER \$SWAY 2>/dev/null; wait 2>/dev/null" EXIT
  for _ in $(seq 100); do
    WAYLAND_DISPLAY=$(ls "$R" | grep -E "^wayland-[0-9]+$" | head -1)
    SWAYSOCK=$(ls "$R"/sway-ipc* 2>/dev/null | head -1)
    [ -n "$WAYLAND_DISPLAY" ] && [ -n "$SWAYSOCK" ] && break
    sleep .1
  done
  [ -n "$SWAYSOCK" ] || { echo "headless sway did not start"; tail -5 "$R/sway.log"; exit 97; }
  export WAYLAND_DISPLAY SWAYSOCK
  python3 "$HERE/vpointer.py" >"$R/pointer.log" 2>&1 & POINTER=$!
  for _ in $(seq 50); do grep -q ready "$R/pointer.log" && break; sleep .1; done
  "$@"' _ "$@"
