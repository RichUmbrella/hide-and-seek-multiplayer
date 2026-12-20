#!/bin/sh
# Runs the test copy of the game with the built DLL: testrun.sh NUMBER [game args]
set -e  # Proton needs a number in the prefix path
cd "$(dirname "$0")/.."
n=$1; shift
[ -d .test/game-$n ] || cp -r --reflink=always "${GAME:-$HOME/Games/HelloNeighborHideAndSeek}" .test/game-$n
bin=$PWD/.test/game-$n/HelloNeighbor/Binaries/Win64
cp target/windows/x86_64-pc-windows-gnu/release/XAPOFX1_5.dll "$bin/"
mkdir -p ".test/prefix-$n"
export STEAM_COMPAT_DATA_PATH="$PWD/.test/prefix-$n" STEAM_COMPAT_CLIENT_INSTALL_PATH="$HOME/.local/share/Steam"
export WINEDLLOVERRIDES="xapofx1_5=n,b" HNS_MP_DEV=1
proton=${PROTON:-$(ls -d "$HOME"/.local/share/com.epicgames.eglv2/compat/runtime/GE-Proton* | sort -V | tail -1)}
cd "$bin"
exec "$proton/proton" waitforexitandrun "$bin/HelloNeighbor-Win64-Shipping.exe" HelloNeighbor -windowed -ResX=1280 -ResY=720 "$@"
