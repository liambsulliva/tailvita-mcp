#!/bin/sh
# builds recorder_app.suprx, the module an app ships and loads, and the test app around it
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
export VITASDK="${VITASDK:-$HOME/vitasdk}"
export PATH="$VITASDK/bin:$PATH"

cmake -S "$HERE" -B "$HERE/build" >/dev/null
cmake --build "$HERE/build" -j4
ls -l "$HERE/build/recorder_app.suprx" "$HERE/build/recorder-test.vpk"
