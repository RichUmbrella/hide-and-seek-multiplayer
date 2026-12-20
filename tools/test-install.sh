#!/bin/sh
# Checks the installer against a made-up home folder that holds a copy of the game: test-install.sh
set -eu
cd "$(dirname "$0")/.."; me=$PWD; h=$(mktemp -d); trap 'rm -rf "$h"' EXIT
src=$me/.test/game-1/HelloNeighbor/Binaries/Win64; exe=HelloNeighbor-Win64-Shipping.exe
g="$h/My Games/Hide and Seek/Win64"; o="$h/steam/Hello Neighbor"; p="$h/.local/share/some launcher/pfx"
mkdir -p "$g" "$o" "$p/drive_c/users/x/AppData/Local/HelloNeighbor"
cp "$src/$exe" "$g/"; echo other game > "$o/$exe"
cp "$me/.test/prefix-1/pfx/user.reg" "$p/user.reg"; cp "$p/user.reg" "$h/reg"
run() { HOME=$h sh "$me/dist/hide-and-seek-multiplayer-linux.sh" "$@"; }
line='"xapofx1_5"="native,builtin"'
run "$h"; run "$h" > /dev/null # twice, as an update
cmp "$g/XAPOFX1_5.dll" dist/XAPOFX1_5.dll
[ ! -e "$o/XAPOFX1_5.dll" ]
[ "$(grep -cxF "$line" "$p/user.reg")" = 1 ]
grep -B1 -xF "$line" "$p/user.reg" | grep -qF "$exe"
run "$h" --uninstall
[ ! -e "$g/XAPOFX1_5.dll" ]; ! grep -qF xapofx1_5 "$p/user.reg"
diff "$h/reg" "$p/user.reg" | grep '^<' && exit 1
rm "$g/$exe"; if run "$h" 2> "$h/err"; then exit 1; fi; grep -q "Did not find" "$h/err"
echo "installer ok"
