#!/bin/bash
# Temporary: what `lk device` makes of Apple's own Mac apps.
set -u
ROOT=$PWD; OUT=$ROOT/try-out; LK=$ROOT/try-bin/lk; F=/Users/Shared/lk-evals
mkdir -p "$OUT" "$F"; n=0; APP=; NAME=
caffeinate -d -t 3000 &
(cd setup/native-ui && exec node node_modules/appium/build/lib/main.js server --address 127.0.0.1 --port 4723) > "$OUT/appium.log" 2>&1 &
for _ in $(seq 40); do curl -s -m 2 http://127.0.0.1:4723/status > /dev/null && break; sleep 1; done

# lk device <arguments> on the app of the moment, with what it says and takes
d() {
  n=$((n + 1)); local file; file=$OUT/$(printf '%03d' $n)-$NAME.txt
  local start=$SECONDS verb=$1; shift
  { echo "\$ lk device $verb $*"; "$LK" device "$verb" "$@" --kind macos --app "$APP"; echo "exit $? after $((SECONDS - start)) s"; } > "$file" 2>&1 < /dev/null
  echo "== $(basename "$file") $(head -1 "$file") :: $(tail -1 "$file")"
}
look() {
  d snapshot; screencapture -x "$OUT/$(printf '%03d' $n)-$NAME.png"
  if tail -1 "$OUT/$(printf '%03d' $n)-$NAME.txt" | grep -q "exit 1"; then
    /usr/bin/sample "$PROCESS" 2 -file "$OUT/$(printf '%03d' $n)-$NAME.sample" > /dev/null 2>&1
  fi
}
source_of() { n=$((n + 1)); "$LK" device source --kind macos --app "$APP" > "$OUT/$(printf '%03d' $n)-$NAME.xml" 2>&1 < /dev/null; }
idle() { echo "idle $(/usr/sbin/ioreg -r -d1 -c IOHIDSystem | grep -o '"HIDIdleTime" = [0-9]*')"; }
app() { NAME=$1; APP=$2; PROCESS=${3:-$2}; echo "#### $NAME $(date -u +%T)"; }

(cd setup/device-evals/pages && exec python3 -m http.server 8765 --bind 127.0.0.1) > /dev/null 2>&1 &
pkill -x TextEdit; pkill -x Calculator; pkill -x Safari; sleep 1; uptime
app calculator com.apple.calculator Calculator; open -a Calculator; sleep 3; look; d tap "7"; d tap "Multiply"; d tap "6"; d tap "Equals"; look

app textedit TextEdit; open -a TextEdit; sleep 2; d press-key cmd+n; sleep 1; d type-text "Tent, stove, map"; d press-key cmd+a
d enter-text "typeface" "Times New Roman"; look; d enter-text "typeface" "Courier"; d enter-text "style" "Bold"; look
d tap "typeface"; look; source_of; d press-key escape; d enter-text "font size" "24"; d press-key enter; look
d press-key cmd+s; sleep 1; d enter-text "Where" "Downloads"; look; d tap "Where"; look; source_of; d press-key escape
d enter-text "Save As" "packing"; d tap "Save"; sleep 1; look; ls ~/Downloads

for name in alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar papa quebec romeo sierra tango uniform victor whiskey xray yankee zulu; do printf 'x\n' > "$F/$name.txt"; done
printf 'x\n' > $F/draft.txt; printf 'y\n' > "$F/draft copy.txt"; mkdir -p $F/Archive; open $F; sleep 2
app finder Finder; look
d drag "alpha.txt" "Archive" --show; sleep 1; ls $F/Archive
d tap "bravo.txt"; d press-key enter; look; d type-text "bravissimo"; d press-key enter; ls $F | grep brav
d enter-text "resize icon" "70%" --show; d tap "View"; d tap "Show Status Bar"; look; source_of; d enter-text "resize icon" "70%" --show
d scroll-to "zulu.txt"; d tap "zulu.txt"; look
d press-key cmd+2; look; d drag "draft copy.txt" "Archive" --show; sleep 1; ls $F/Archive
d press-key cmd+3; look; d tap "Archive"; look; d drag "delta.txt" "Archive"; sleep 1; ls $F/Archive; look; source_of
d tap "echo.txt"; look; d press-key enter; look; source_of; d type-text "echoes"; d press-key enter; look; ls $F | grep echo
d press-key cmd+1; d tap "Group"; d tap "Kind"; look; d tap "Group"; d tap "None"; look
d hold "Archive" --show; d tap "Open With"; d press-key escape; look
d tap "Search"; d type-text "kilo"; sleep 2; look; source_of; d press-key escape; d press-key cmd+w

app settings "System Settings"; d open "System Settings"; d tap "Appearance"; sleep 1; look; d enter-text "Sidebar icon size" "Small"; look; d enter-text "Sidebar icon size" "Medium"
d tap "Desktop & Dock"; sleep 1; look; source_of; d enter-text "Size" "60%"; look; d tap "Automatically hide and show the Dock"; look; d tap "Automatically hide and show the Dock"
d tap "General"; sleep 1; look; d tap "About"; sleep 1; look; d back; sleep 1; look
d enter-text "Search" "wallpaper"; sleep 2; look; source_of

app dictionary Dictionary; d open Dictionary; sleep 2; look; d enter-text "Search" "ephemeral"; sleep 2; look; source_of

app safari Safari; for _ in $(seq 20); do curl -s http://127.0.0.1:8765/signup.html > /dev/null && break; sleep 1; done
open -a Safari http://127.0.0.1:8765/signup.html; sleep 6; look
d enter-text "Name" "Ada"; d enter-text "Email" "ada@example.com"; d enter-text "Plan" "Team"; look; source_of; d tap "I accept the terms"; look; d tap "Create account"; sleep 1; look
d open-url http://127.0.0.1:8765/dialog.html; sleep 2; d tap "Delete project" --show; source_of; d tap "OK"; look
d press-key cmd+l; d type-text "127.0.0.1:8765/list.html"; d press-key enter; sleep 2; look; d scroll-to "Zara Quill"; d tap "Zara Quill"; sleep 1; look; d back; sleep 1; look
d open-url http://127.0.0.1:8765/slider.html; sleep 2; look; source_of
d open-url http://127.0.0.1:8765/sort.html; sleep 2; look; d open-url http://127.0.0.1:8765/cards.html; sleep 2; look; source_of
true
