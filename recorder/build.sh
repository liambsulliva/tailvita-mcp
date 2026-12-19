#!/bin/sh
# builds screen-recorder.vpk: the bubble and the two modules it installs
set -eu

HERE="$(cd "$(dirname "$0")" && pwd)"
export VITASDK="${VITASDK:-$HOME/vitasdk}"
export PATH="$VITASDK/bin:$PATH"

cmake -S "$HERE" -B "$HERE/build" >/dev/null
cmake --build "$HERE/build" -j4
ls -l "$HERE/build/screen-recorder.vpk"
