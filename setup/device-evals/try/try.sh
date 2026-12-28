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
app textedit TextEdit; open -a TextEdit; sleep 2; d press-key cmd+n; sleep 1; d type-text "Tent, stove, map"; d press-key cmd+a
d tap "typeface"; look; source_of; d scroll down; look; source_of; d press-key escape
d enter-text "typeface" "Times New Roman"; look; d tap "typeface"; d tap "Courier New"; look
d tap "typeface"; d scroll-to "Verdana"; look; d press-key escape
d tap "typeface"; d type-text "Verd"; look; d press-key enter; look
d tap "typeface"; d tap "Helvetica"; look

for name in alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar papa quebec romeo sierra tango uniform victor whiskey xray yankee zulu; do printf 'x\n' > "$F/$name.txt"; done
printf 'x\n' > $F/draft.txt; printf 'y\n' > "$F/draft copy.txt"; mkdir -p $F/Archive; open $F; sleep 2
app finder Finder; d press-key cmd+1; look
d drag "alpha.txt" "Archive" --show; d drag "bravo.txt" "Archive" --show; sleep 1; ls $F/Archive
d scroll-to "zulu.txt"; d tap "zulu.txt"; look
d press-key cmd+2; look; source_of; d drag "draft copy.txt" "Archive" --show; d tap "Size"; look; sleep 1; ls $F/Archive
d press-key cmd+3; d drag "delta.txt" "Archive" --show; sleep 1; ls $F/Archive; d press-key cmd+w

app safari Safari; for _ in $(seq 20); do curl -s http://127.0.0.1:8765/signup.html > /dev/null && break; sleep 1; done
open -a Safari http://127.0.0.1:8765/sort.html; sleep 6; look; source_of
d drag "Add the tea" "Pour the water in" --show; d drag "Fill the kettle" "Warm the pot" --show
d open-url http://127.0.0.1:8765/board.html; sleep 2; look; source_of
d open-url http://127.0.0.1:8765/slider.html; sleep 2; d enter-text "Volume" "70%" --show; d tap "Apply" --show
d open-url http://127.0.0.1:8765/hold.html; sleep 2; look; d open-url http://127.0.0.1:8765/slow.html; sleep 2; look; d open-url http://127.0.0.1:8765/note.html; sleep 2; look; source_of
true
