#!/bin/sh
# Builds and runs the app's host tests.
set -eu
cd "$(dirname "$0")"
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
cc -std=gnu11 -Wall -Wextra -g -fsanitize=address,undefined -o "$out/ui" ui_test.c ../app/ui.c ../app/json.c
"$out/ui"
