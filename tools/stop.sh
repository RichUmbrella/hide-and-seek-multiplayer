#!/bin/sh
# Closes the test games, never your real one.
for p in $(pgrep -f "hide-and-seek-multiplayer.*Shipping.exe"); do kill "$p" 2>/dev/null; done
sleep 5
