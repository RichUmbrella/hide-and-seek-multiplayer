#!/bin/sh
# Closes the test games, never your real one, and the invisible screens they ran on.
for p in $(pgrep -f "hide-and-seek-multiplayer.*Shipping.exe"); do kill "$p" 2>/dev/null; done
sleep 5
# The screens do not always close when asked.
for p in $(pgrep -f "gamescope.*tools/testrun.sh"); do kill "$p" 2>/dev/null; done
sleep 2
for p in $(pgrep -f "gamescope.*tools/testrun.sh"); do kill -9 "$p" 2>/dev/null; done
