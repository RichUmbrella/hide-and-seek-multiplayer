#!/bin/sh
# Starts test game 1 and opens its main menu.
cd "$(dirname "$0")/.."
tools/stop.sh
setsid nohup tools/testrun.sh 1 > .test/1.log 2>&1 &
sleep 52
WAIT=8 tools/dev.sh 1 "key 13"
