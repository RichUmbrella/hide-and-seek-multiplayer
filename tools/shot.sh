#!/bin/sh
# shot.sh NUMBER NAME  Saves a test game's screen, menus included, to .test/shots/NAME.png
cd "$(dirname "$0")/.."
WAIT=3 tools/dev.sh "$1" "exec shot showui" > /dev/null
cp "$(find ".test/prefix-$1" -path '*Screenshots*' -name '*.png' -printf '%T@ %p\n' | sort -n | tail -1 | cut -d' ' -f2-)" ".test/shots/$2.png"
