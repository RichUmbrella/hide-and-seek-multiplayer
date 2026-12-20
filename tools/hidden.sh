#!/bin/sh
# hidden.sh NUMBER  Runs a test copy on an invisible screen: no window, focus or sound on the desktop.
cd "$(dirname "$0")/.." || exit 1
# Without the desktop's display variables the game cannot reach it, even if gamescope fails.
exec env -u DISPLAY -u WAYLAND_DISPLAY PULSE_SERVER=/nonexistent nice -n 19 \
  gamescope --backend headless -W 1280 -H 720 -r 60 -- tools/testrun.sh "$@"
