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
d screenshot "$OUT/shot-calculator.png"; d tap "View"; d tap "Scientific"; look; d type-text "12*3"; d press-key enter; look; d tap "View"; d tap "Basic"; d press-key "cmd+2"; look; d press-key "cmd+1"

printf 'Old text that has to go.\n' > $F/letter.txt; open -a TextEdit $F/letter.txt; sleep 2
app textedit TextEdit; look
d tap "Format"; d tap "Font"; look; source_of; d tap "Bold"; look; d press-key escape; d press-key escape
d tap "Format"; d tap "Make Rich Text"; look; d tap "Edit"; look; d tap "Find"; look; d tap "Find and Replace…"; look; d press-key escape
d tap "@e2"; d press-key cmd+down; d press-key cmd+shift+left; d press-key cmd+b; look; d screenshot "$OUT/shot-textedit.png"
d press-key cmd+n; sleep 1; d type-text "Tent, stove, map"; d press-key cmd+s; sleep 1; look
d enter-text "Save As" "packing"; d enter-text "File Format" "Web Page (.html)"
d tap "Where"; look; source_of; d tap "Downloads"; sleep 1; look; d enter-text "Where" "Desktop"; look
d press-key cmd+shift+g; sleep 1; look; source_of; d type-text "$F"; sleep 1; look; d press-key enter; sleep 1; look; d tap "Save"; sleep 1; look; ls $F

for name in alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima mike november oscar papa quebec romeo sierra tango uniform victor whiskey xray yankee zulu; do printf 'x\n' > "$F/$name.txt"; done
printf 'x\n' > $F/draft.txt; printf 'y\n' > "$F/draft copy.txt"; mkdir -p $F/Archive; open $F; sleep 2
app finder Finder; look; source_of
d enter-text "resize icon" "70%" --show
d drag "alpha.txt" "Archive" --show; sleep 1; ls $F/Archive
d tap "bravo.txt"; d press-key enter; look; source_of; d type-text "bravissimo"; d press-key enter; ls $F | grep brav
d press-key cmd+2; look; d drag "draft copy.txt" "Archive" --show; sleep 1; ls $F/Archive; look
d tap "draft.txt"; d press-key enter; look; d enter-text "@e1" "final.txt"; d press-key enter; look; ls $F | grep final
d hold "Archive" --show; d tap "Open With"; look; source_of; d press-key escape; d press-key escape
d hold "Archive"; d tap "Get Info"; look; d press-key cmd+w; look
d tap "Archive"; d press-key cmd+o; look; d back; look
d tap "charlie.txt"; d press-key cmd+delete; sleep 1; ls $F | grep -c charlie
d tap "Group"; look; source_of; d press-key escape
d press-key cmd+3; look; source_of; d tap "Archive"; look; d drag "delta.txt" "Archive"; sleep 1; ls $F/Archive; look
d tap "View"; look; d press-key escape; d tap "Show Fonts"; d tap "Go"; d tap "Go to Folder…"; sleep 1; look; source_of; d press-key escape; d press-key cmd+w

sips -s format png -z 200 400 /System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns --out $F/wide.png > /dev/null; open -a Preview $F/wide.png; sleep 3
app preview Preview; look; d tap "Tools"; look; d tap "Adjust Size…"; look; source_of; d enter-text "@e8" "pixels"; look; d enter-text "Width" "100"; look; d tap "OK"; sleep 1; d press-key cmd+s; sleep 1; sips -g pixelWidth -g pixelHeight $F/wide.png
d tap "Tools"; d tap "Rotate Left"; sleep 1; d press-key cmd+s; sleep 1; sips -g pixelWidth -g pixelHeight $F/wide.png

app settings "System Settings"; d open "System Settings"; d tap "Appearance"; sleep 1; look; d enter-text "@e40" "Small"; look; d enter-text "@e40" "Medium"
app chess Chess; d open Chess; sleep 3; look; d screenshot "$OUT/shot-chess.png"; d drag "467,516" "465,411"; sleep 2; look

(cd setup/device-evals/pages && exec python3 -m http.server 8765 --bind 127.0.0.1) > /dev/null 2>&1 &
app safari Safari; open -a Safari http://127.0.0.1:8765/signup.html; sleep 6; look
d enter-text "Plan" "Team"; look; source_of; d tap "I accept the terms"; d enter-text "Email" "ada@example.com"; look
d open-url http://127.0.0.1:8765/dialog.html; sleep 2; d tap "Delete project" --show; look; source_of
d press-key cmd+l; d type-text "127.0.0.1:8765/list.html"; d press-key enter; sleep 2; look; d scroll-to "Zara Quill"; d back; sleep 1; look
true
