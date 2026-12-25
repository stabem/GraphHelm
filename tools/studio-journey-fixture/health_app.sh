#!/usr/bin/env bash
# #3167: the app under test of the fixture's `runtime-health` journey, for the fixture that presses
# Approve. fixture.sh copies it into the fixture project as the project's isolated launcher.
#
#   health_app.sh up <dir> <runtime port, unused> <app port>
#   health_app.sh down <dir>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
case "${1:-}" in
  up)
    mkdir -p "$2"
    echo "$4" > "$2/port"
    nohup node "$here/health_app.mjs" "$4" > /dev/null 2>&1 < /dev/null & ;;
  down)
    if [ -f "$2/port" ]; then curl -s --max-time 5 "http://127.0.0.1:$(cat "$2/port")/__stop" > /dev/null || true; fi ;;
  *) exit 2 ;;
esac
