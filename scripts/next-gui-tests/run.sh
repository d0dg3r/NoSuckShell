#!/usr/bin/env bash
# Build the NoSuckShell Next tests and run each one in its own invisible desktop, several at a time.
# Usage: run.sh [test-binary regex] [test-name regex]   JOBS sets how many run at once.
set -u
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
for tool in sway swaymsg dbus-run-session grim wtype wl-copy tesseract magick gdbus python3; do
  command -v "$tool" >/dev/null || { echo "missing tool: $tool" >&2; exit 2; }
done
cd "$ROOT" || exit 2
BUILD=$(cargo test -p nosuckshell-next --no-run 2>&1) || { echo "$BUILD" | tail -40; exit 1; }
BINARIES=$(sed -n 's/.*Executable.*(\(.*\))$/\1/p' <<<"$BUILD" | grep -E "/(${1:-.*})-[0-9a-f]+$")
CORES=$(nproc)
JOBS=${JOBS:-$((CORES > 3 ? CORES * 3 / 5 : 1))}
LOGS="$ROOT/target/next-gui-tests"
mkdir -p "$LOGS"
export HERE ROOT LOGS
cd "$ROOT/apps/next" || exit 2
RESULT=$(for binary in $BINARIES; do
  name=$(basename "$binary"); name=${name%-*}
  "$ROOT/$binary" --list 2>/dev/null | sed -n 's/: test$//p' | grep -E "${2:-.}" | sed "s#^#$binary $name #"
done | xargs -r -P "$JOBS" -L1 bash -c '
  log="$LOGS/$1.${2//::/.}.log"
  export SHOTS="${log%.log}.shots"
  rm -rf "$SHOTS"
  if "$HERE/sandbox.sh" "$ROOT/$0" --exact "$2" >"$log" 2>&1 && grep -q "1 passed" "$log"; then
    echo "ok   $1 $2"
  else
    echo "FAIL $1 $2 | $(grep -a -A1 panicked "$log" | tail -1 | cut -c1-230)"
  fi' | sort)
grep '^FAIL' <<<"$RESULT"
FAILED=$(grep -c '^FAIL' <<<"$RESULT")
echo "$(grep -c '^ok' <<<"$RESULT") passed, $FAILED failed. Logs: $LOGS"
[ "$FAILED" -eq 0 ] && grep -q '^ok' <<<"$RESULT"
