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

pkill -x TextEdit; pkill -x Calculator; pkill -x Safari; sleep 1; uptime
app calculator com.apple.calculator Calculator; open -a Calculator; sleep 3; look
d tap "7"; d tap "Multiply"; d tap "@e11"; d press-key enter; look
d tap "View"; look; source_of; d screenshot "$OUT/shot-calculator.png"; idle; sleep 3; idle; d press-key escape; idle; d tap "View"; idle; d tap "Scientific"; look; d tap "View"; d tap "Basic"; d press-key delete
d tap "Scientific"

printf 'Old text that has to go.\n' > $F/letter.txt; printf 'second\n' > $F/warm.txt; open -a TextEdit $F/warm.txt; sleep 2; open -a TextEdit $F/letter.txt; sleep 2
app textedit TextEdit; look
d enter-text "@e2" "Zoe said it is 100% - 日本 & <ok>"; look; d press-key cmd+s; sleep 1; cat $F/letter.txt
d screenshot "$OUT/shot-textedit.png"; d tap "warm.txt" --show; look; d tap "letter.txt" --show
d tap "Format"; look; source_of; d tap "Font"; look; source_of; d press-key escape; d press-key escape; look
d hold "@e2"; look; source_of; d press-key escape
d press-key cmd+f; look; d enter-text "Find" "100"; look; d press-key escape
d press-key cmd+n; d type-text "Tent, stove, map"; d press-key cmd+s; sleep 1; look
d enter-text "Save As" "packing"; d enter-text "File Format" "Web Page (.html)"; look
d enter-text "Where" "Downloads"; look; d tap "Cancel"; look
d enter-text "File Format" "nothing like it"

for name in alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar papa quebec romeo sierra tango uniform victor whiskey xray yankee zulu; do printf 'x\n' > "$F/$name.txt"; done
printf 'x\n' > $F/draft.txt; printf 'y\n' > "$F/draft copy.txt"; mkdir -p $F/Archive; open $F; sleep 2
app finder Finder; look
d press-key cmd+2; look; source_of; d scroll-to "zulu.txt" --show; look; d scroll up; look; d scroll down; look
d scroll-to "draft.txt"; d tap "draft.txt" --show; d press-key enter; look; source_of; d type-text "final"; d press-key enter; ls $F
d drag "draft copy.txt" "Archive"; sleep 1; ls $F/Archive; look
d hold "Archive" --show; look; source_of; d tap "Get Info"; look; d press-key cmd+w
d tap "Archive"; d press-key cmd+o; look; d back; look
d tap "alpha.txt"; d press-key cmd+delete; ls $F | head -3
d tap "Group"; look; source_of; d press-key escape
d press-key cmd+3; look; source_of
d tap "Show Fonts"; d press-key cmd+w

sips -s format png -z 200 400 /System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns --out $F/wide.png > /dev/null; open -a Preview $F/wide.png; sleep 3
app preview Preview; look; d tap "Tools"; d tap "Adjust Size…"; look; source_of; d enter-text "Width" "100"; look; d tap "OK"; d press-key cmd+s; sleep 1; sips -g pixelWidth -g pixelHeight $F/wide.png

app dictionary Dictionary; d open Dictionary --show; d enter-text "Search" "petrichor"; d press-key enter; sleep 1; look; source_of; d tap "Thesaurus"; look
app settings "System Settings"; d open "System Settings" --show; d tap "Appearance" --show; look; source_of; d scroll-to "Keyboard" --show; d tap "General"; d scroll-to "About"; d tap "About"; sleep 1; look; d back; look
app chess Chess; d open Chess; sleep 3; look; d drag "white pawn, e2" "e4"; sleep 1; look

(cd setup/device-evals/pages && exec python3 -m http.server 8765 --bind 127.0.0.1) > /dev/null 2>&1 &
app safari Safari; open -a Safari http://127.0.0.1:8765/index.html; sleep 6; look
d open-url http://127.0.0.1:8765/signup.html; sleep 2; look; source_of; d enter-text "Name" "Grace Hopper"; look; d press-key tab; look
d open-url http://127.0.0.1:8765/slider.html; sleep 2; look; source_of; d enter-text "@e2" "70%"; look
d open-url http://127.0.0.1:8765/cards.html; sleep 2; look; d scroll down; look
d open-url http://127.0.0.1:8765/dialog.html; sleep 2; look; source_of
d open-url http://127.0.0.1:8765/list.html; sleep 2; d scroll-to "Zara Quill" --show; look
d back; look; d scroll up
true
