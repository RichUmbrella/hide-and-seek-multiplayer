#!/bin/sh
# Hide and Seek Multiplayer: installer for Linux. The mod itself is attached to the end of this file.
#   sh FILE               install (or update)
#   sh FILE --uninstall   remove
#   Add the game's folder at the end if it is not found by itself.
set -eu
EXE=HelloNeighbor-Win64-Shipping.exe
BUILD=0f79cf018fa35172f1c5b903968e2219bf63393a154c9e315ad31255992c938f
DLL=XAPOFX1_5.dll
die() { printf '\n%s\n' "$*" >&2; exit 1; }

remove=; dir=
for a in "$@"; do case $a in --uninstall) remove=1 ;; -*) die "Unknown option: $a" ;; *) dir=$a ;; esac; done
[ "$(id -u)" != 0 ] || die "Run this as your normal user, without sudo."
[ -z "$dir" ] || [ -d "$dir" ] || die "Not a folder: $dir"
if ps -eo args | grep -v grep | grep -qF "$EXE"; then die "Close the game first, then run this again."; fi

tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
echo "Looking for the game..."
if [ -n "$dir" ]; then set -- "$dir"; else set -- "$HOME"; for d in /mnt /media /run/media /games; do [ ! -d "$d" ] || set -- "$@" "$d"; done; fi
# Hello Neighbor, the first game, has a program of the same name, so the contents decide.
find "$@" \( -name .test -o -name Trash -o -name .snapshots \) -prune -o -type f -name "$EXE" -print 2>/dev/null > "$tmp/exes" || true
: > "$tmp/games"
while IFS= read -r f; do
  if [ "$(sha256sum < "$f" | cut -d' ' -f1)" = "$BUILD" ]; then dirname "$f" >> "$tmp/games"; fi
done < "$tmp/exes"
[ -s "$tmp/games" ] || die "Did not find Hello Neighbor: Hide and Seek (Epic), or it is another version than the mod was made for.
If you know where it is, run this again with its folder:  sh $0 \"/path/to/the/game\""

# The Windows environments the game has run in: it keeps its settings there.
find "$HOME" \( -name .test -o -name Trash -o -name .snapshots -o -name dosdevices \) -prune -o -type d -path '*/AppData/Local/HelloNeighbor' -print 2>/dev/null > "$tmp/saves" || true
: > "$tmp/regs"
while IFS= read -r s; do
  r=${s%%/drive_c/*}/user.reg
  if [ -f "$r" ] && ! grep -qxF "$r" "$tmp/regs"; then printf '%s\n' "$r" >> "$tmp/regs"; fi
done < "$tmp/saves"
if [ -z "$remove" ] && [ ! -s "$tmp/regs" ]; then die "Found the game, but it has not been played on this PC yet. Start it once, close it, then run this again."; fi

# Wine writes its settings back when it stops, which would undo ours.
while IFS= read -r r; do
  for e in /proc/[0-9]*/environ; do
    p=${e%/environ}
    if [ "$(cat "$p/comm" 2>/dev/null)" = wineserver ] && tr '\0' '\n' < "$e" 2>/dev/null | grep -qF "WINEPREFIX=${r%/user.reg}"; then
      die "Wine is still running for this game. Close the game and its launcher, wait a few seconds, then run this again."
    fi
  done
done < "$tmp/regs"

if [ -z "$remove" ]; then
  n=$(awk '/^#DLL-STARTS-HERE$/ { print NR + 1; exit }' "$0")
  [ -n "$n" ] || die "This installer is incomplete. Download it again."
  tail -n +"$n" "$0" > "$tmp/mod.dll"
  [ "$(sha256sum < "$tmp/mod.dll" | cut -d' ' -f1)" = "@SHA@" ] || die "This installer is damaged. Download it again."
fi
while IFS= read -r g; do
  if [ -n "$remove" ]; then rm -f "$g/$DLL"; echo "Removed from $g"
  else cp "$tmp/mod.dll" "$g/$DLL.new"; mv -f "$g/$DLL.new" "$g/$DLL"; echo "Installed in $g"; fi
done < "$tmp/games"

# Wine uses its own copy of this file unless told otherwise. Only for this game's program.
key='[Software\\Wine\\AppDefaults\\'$EXE'\\DllOverrides]'
while IFS= read -r r; do
  # Drops our line wherever it is, then adds it under the key, making the key if needed.
  KEY=$key ADD=${remove:-0} awk '
    function add() { if (ENVIRON["ADD"] == "0") print "\"xapofx1_5\"=\"native,builtin\"" }
    index($0, "[") == 1 { in_key = index($0, ENVIRON["KEY"]) == 1 }
    in_key && index($0, "\"xapofx1_5\"=") == 1 { next }
    { print }
    in_key && index($0, "[") == 1 { add(); done = 1 }
    END { if (!done && ENVIRON["ADD"] == "0") { print ""; print ENVIRON["KEY"] " 0"; add() } }
  ' "$r" > "$tmp/reg"
  [ -s "$tmp/reg" ] || die "Could not update $r"
  if ! cmp -s "$tmp/reg" "$r"; then
    [ -e "$r.before-hns-mp" ] || cp -p "$r" "$r.before-hns-mp"
    cat "$tmp/reg" > "$r"
  fi
done < "$tmp/regs"

if [ -n "$remove" ]; then echo "Done. Your saves were kept."; else echo "Done. Start the game as usual: MULTIPLAYER is in the main menu."; fi
exit 0
#DLL-STARTS-HERE
