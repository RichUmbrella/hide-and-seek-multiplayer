#!/bin/sh
# Starts two test games, joins them by lobby code and opens a chapter: duo.sh [STAGE NUMBER]
cd "$(dirname "$0")/.."
for p in $(pgrep -f "hide-and-seek-multiplayer.*Shipping.exe"); do kill "$p" 2>/dev/null; done
sleep 6
for n in 1 2; do setsid nohup tools/testrun.sh $n > .test/$n.log 2>&1 & sleep 10; done
sleep 60
code=$(WAIT=9 tools/dev.sh 1 "host Host" | sed -n 's/.*code: "\(.*\)".*/\1/p')
echo "code $code"
WAIT=10 tools/dev.sh 2 "join $code Friend" | head -5
WAIT=45 tools/dev.sh 1 "start ${1:-1}" | head -30
