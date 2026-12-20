#!/bin/sh
# dev.sh NUMBER COMMAND...  Sends developer commands to a running test game and prints new log lines.
n=$1; shift
cd "$(dirname "$0")/../.test/game-$n/HelloNeighbor/Binaries/Win64" || exit 1
n=$(wc -l < hns-mp.log)
printf '%s\n' "$@" > hns-mp.tmp && mv hns-mp.tmp hns-mp.cmd
sleep "${WAIT:-3}"
tail -n +$((n + 1)) hns-mp.log
