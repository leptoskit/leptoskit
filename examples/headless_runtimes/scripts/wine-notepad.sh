#!/bin/sh
# Headless Notepad smoke. The runner sets WINEPREFIX, PATH, and DISPLAY's
# dependencies. Network stays off; this script does not download anything.
set -eu

work="${LK_WORK:?}"
export WINEPREFIX="${WINEPREFIX:-$work/prefix}"
export WINEDEBUG="${WINEDEBUG:--all}"
export WINEDLLOVERRIDES="${WINEDLLOVERRIDES:-mscoree=d;mshtml=d}"

Xvfb :99 -screen 0 1280x800x24 -nolisten tcp >"$work/xvfb.log" 2>&1 &
xvfb=$!
trap 'kill "$xvfb" 2>/dev/null || true' EXIT
sleep 0.8
export DISPLAY=:99
export XAUTHORITY=

wine64 notepad >"$work/notepad.log" 2>&1 &
np=$!

found=0
i=0
while [ "$i" -lt 50 ]; do
	if xdotool search --name Notepad >/dev/null 2>&1 || xdotool search --class notepad >/dev/null 2>&1; then
		found=1
		break
	fi
	i=$((i + 1))
	sleep 0.3
done
echo "notepad window found=$found" >>"$work/notepad.log"

# The window sits at the top left of the 1280x800 screen. Click the page
# and type even when the title search misses (Wine's title is not always
# "Notepad" before the first paint).
xdotool mousemove 240 180 click 1 type --delay 20 'hello-from-notepad' || true
sleep 0.6

ffmpeg -loglevel error -y -f x11grab -video_size 1280x800 -i :99 -frames:v 1 "$work/notepad.png" || true
kill "$np" 2>/dev/null || true
wait "$np" 2>/dev/null || true

if [ ! -s "$work/notepad.png" ]; then
	echo "notepad.png is missing or empty (window found=$found)" >&2
	exit 1
fi
