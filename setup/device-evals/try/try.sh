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
app() { NAME=$1; APP=$2; PROCESS=${3:-$2}; echo "#### $NAME $(date -u +%T)"; }

pkill -x TextEdit; pkill -x Calculator; pkill -x Safari; sleep 1; uptime
app first com.apple.calculator Calculator; open -a Calculator; sleep 3; look

app calculator Calculator; look; source_of
d tap "3"; d tap "Multiply"; d press-key 4; d press-key enter; look
d tap "View" --show; look; d press-key escape; d press-key cmd+2; look

printf 'Old text that has to go.\n' > $F/letter.txt; open -a TextEdit $F/letter.txt; sleep 2
app textedit TextEdit; look; source_of
d press-key cmd+a; d type-text 'Dear Ada, the meeting moved to Friday at 14:30.'; look
d press-key cmd+s; sleep 1; cat $F/letter.txt
d enter-text "@e1" "Zoë said \"it's 100%\" — 日本 & <ok>"; look; d press-key cmd+s; sleep 1; cat $F/letter.txt
d tap "Format"; look; d press-key escape; d press-key escape
d press-key cmd+f; look; d press-key escape
d press-key cmd+n; d type-text "Tent, stove, map"; d press-key cmd+s; sleep 1; look; source_of
d press-key escape

printf 'x\n' > $F/draft.txt; printf 'y\n' > "$F/draft copy.txt"; mkdir -p $F/Archive; open $F; sleep 2
app finder Finder; look; source_of
d press-key cmd+2; look; d tap "draft.txt" --show; d press-key enter; look; d type-text "final"; d press-key enter; ls $F
d drag "draft copy.txt" "Archive"; sleep 1; ls $F $F/Archive; look
d press-key cmd+shift+n; sleep 1; look; d type-text "Invoices"; d press-key enter; ls $F
d hold "Archive" ; look; d press-key escape

sips -s format png -z 200 400 /System/Library/CoreServices/CoreTypes.bundle/Contents/Resources/GenericFolderIcon.icns --out $F/wide.png > /dev/null; open -a Preview $F/wide.png; sleep 3
app preview Preview; look; source_of; d tap "Tools" --show; d press-key escape; d press-key cmd+l; d press-key cmd+s; sleep 1; sips -g pixelWidth -g pixelHeight $F/wide.png

app dictionary Dictionary; d open Dictionary --show; look; source_of; d enter-text "Search" "petrichor"; d press-key enter; sleep 1; look
app settings "System Settings"; d open "System Settings" --show; look; source_of; d tap "General" --show; d scroll-to "About"; d tap "About"; sleep 1; look; d back; look
app chess Chess; d open Chess; sleep 2; look; source_of; d drag "white pawn, e2" "e4"; sleep 1; look

(cd setup/device-evals/pages && exec python3 -m http.server 8765 --bind 127.0.0.1) > /dev/null 2>&1 &
app safari Safari; open -a Safari http://127.0.0.1:8765/index.html; sleep 6; look; source_of
d open-url http://127.0.0.1:8765/signup.html; look
open -a Safari http://127.0.0.1:8765/signup.html; sleep 3; look; d enter-text "Name" "Grace Hopper"; d press-key tab; look
open -a Safari http://127.0.0.1:8765/slider.html; sleep 3; look; d enter-text "@e1" "70%"; look
open -a Safari http://127.0.0.1:8765/cards.html; sleep 3; look; d scroll down; look
open -a Safari http://127.0.0.1:8765/dialog.html; sleep 3; look
open -a Safari http://127.0.0.1:8765/list.html; sleep 3; look; d scroll-to "Zara Quill" --show
true
