#!/bin/bash
# Build Tailnet MCP: one bubble, two programs.
#
#   eboot.bin   the app (app/): a small screen that starts and controls the
#               service.
#   eboot2.bin  the service: tailnet-listener built with `--features daemon`,
#               in a SELF that carries a memory budget.
#
# The two-program layout and the SFO pair (sfo_make.py) are what a Vita
# background-app package needs; see THIRD_PARTY.md for where they come from.
#
# build/ then has the files of a release (API.md): tailnet-mcp.vpk,
# tailnet-mcp-api<N>.json, and the VitaCompanion files that src/install.rs
# downloads. The version is the one in ../Cargo.toml.
#
# On the Mac:      mac-run --get tailnet/daemon/build/ ./build.sh
# On the NAS:      nice -n 15 ./build.sh
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
TAILNET="$(dirname "$HERE")"
export VITASDK="${VITASDK:-$HOME/vitasdk}"
export PATH="$VITASDK/bin:$HOME/.cargo/bin:$PATH"
export TARGET_AR="${TARGET_AR:-arm-vita-eabi-ar}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"

OUT="$HERE/build"
mkdir -p "$OUT"

LAUNCHER_ID="TVIT00013"; LAUNCHER_TITLE="Tailnet MCP"
SERVICE_ID="TVIT00014";  SERVICE_TITLE="Tailnet MCP service"
CONTENT_TAIL="TAILNETDAEMON000"

VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$TAILNET/Cargo.toml" | head -1)"
API="$(sed -n 's/^pub const API_VERSION: u32 = \([0-9]*\);$/\1/p' "$TAILNET/src/api.rs")"
[ -n "$VERSION" ] && [ -n "$API" ] || { echo "can't read the version or the API version" >&2; exit 1; }

echo "==> VitaCompanion files"
for FILE in vitacompanion.suprx vitacompanion_kernel.skprx vitacompanion-LICENSE.txt; do
  cp "$HERE/vitacompanion/$FILE" "$OUT/$FILE"
done
for FILE in vitacompanion.suprx vitacompanion_kernel.skprx; do
  SUM="$( (sha256sum "$OUT/$FILE" 2>/dev/null || shasum -a 256 "$OUT/$FILE") | cut -d' ' -f1)"
  grep -q "\"$SUM\"" "$TAILNET/src/install.rs" || { echo "$FILE doesn't match src/install.rs" >&2; exit 1; }
done

# The service's budget, in KiB. Measured on the Vita with a 6 MiB heap and a
# 16 MiB budget: 3.0 MiB free at start, 2.0 MiB free once every thread was
# up, so everything but the heap takes about 8.2 MiB (image, thread stacks,
# network memory), plus 96 KiB per open connection. With the 2 MiB heap
# (src/main.rs) that is about 11 MiB at full load. A screenshot borrows one
# more 2.0 MiB block for the frame (src/capture.rs). 15 MiB leaves about
# 2 MiB spare. A background service is the first thing the system ends when
# memory runs short beside an enlarged-memory game, so smaller is safer.
# (16 MiB was the first value tried and is known to start beside one.)
MEMSIZE_KB=15360
ATTRIBUTE=3

echo "==> app, SceShell module, kernel capture helper"
# vita.cmake keeps SELF flags in the cache, so an old folder can change the build.
rm -rf "$OUT/cmake"
cmake -S "$HERE" -B "$OUT/cmake" >/dev/null
cmake --build "$OUT/cmake" -j2 >/dev/null

echo "==> service: cargo vita build (features: daemon)"
# Its own target dir, so the app build's artifacts are not overwritten.
(cd "$TAILNET" && TAILNET_DAEMON_STUBS="$OUT/cmake" cargo vita build velf -p tailnet-listener --release \
    --features daemon --target-dir "$TAILNET/target/daemon")
VELF="$TAILNET/target/daemon/armv7-sony-vita-newlibeabihf/release/tailnet-listener.velf"
vita-make-fself -c -m "$MEMSIZE_KB" -at "$ATTRIBUTE" "$VELF" "$OUT/eboot2.bin"

echo "==> check the budget landed in the SELF"
python3 - "$OUT/eboot2.bin" "$ATTRIBUTE" "$MEMSIZE_KB" <<'PY'
import struct, sys
path, attr, memsize = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
data = open(path, "rb").read()
at = data.find(struct.pack("<4I", 1, attr, 0, memsize))
if at < 0:
    sys.exit(f"{path}: control info 6 lacks ATTRIBUTE={attr} MEMSIZE={memsize} KiB")
print(f"    ATTRIBUTE={attr} MEMSIZE={memsize} KiB at {at:#x}")
PY

echo "==> param.sfo / param2.sfo"
python3 "$HERE/sfo_make.py" --out "$OUT" \
  --launcher-id "$LAUNCHER_ID" --launcher-title "$LAUNCHER_TITLE" \
  --service-id "$SERVICE_ID" --service-title "$SERVICE_TITLE" \
  --tail "$CONTENT_TAIL"

echo "==> vpk"
rm -f "$OUT"/*.vpk "$OUT"/tailnet-mcp-api*.json
printf '{"version":"%s","api":%s}\n' "$VERSION" "$API" > "$OUT/release.json"
vita-pack-vpk \
  -s "$OUT/param.sfo" \
  -b "$OUT/cmake/eboot.bin" \
  -a "$OUT/eboot2.bin=eboot2.bin" \
  -a "$OUT/param2.sfo=sce_sys/param2.sfo" \
  -a "$OUT/cmake/tailnet_shell.suprx=tailnet_shell.suprx" \
  -a "$OUT/cmake/tailnet_capture.skprx=tailnet_capture.skprx" \
  -a "$OUT/release.json=release.json" \
  -a "$HERE/assets/icon0.png=sce_sys/icon0.png" \
  -a "$HERE/assets/bg0.png=sce_sys/livearea/contents/bg0.png" \
  -a "$HERE/assets/startup.png=sce_sys/livearea/contents/startup.png" \
  -a "$HERE/assets/template.xml=sce_sys/livearea/contents/template.xml" \
  "$OUT/tailnet-mcp.vpk"
SIZE="$(wc -c < "$OUT/tailnet-mcp.vpk" | tr -d ' ')"
SHA="$( (sha256sum "$OUT/tailnet-mcp.vpk" 2>/dev/null || shasum -a 256 "$OUT/tailnet-mcp.vpk") | cut -d' ' -f1)"
printf '{"version":"%s","api":%s,"file":"tailnet-mcp.vpk","size":%s,"sha256":"%s"}\n' \
  "$VERSION" "$API" "$SIZE" "$SHA" | tee "$OUT/tailnet-mcp-api$API.json"
