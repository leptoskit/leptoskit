#!/usr/bin/env bash
# Runs on a booted emulator: installs the voice and the app, and has TalkBack read it.
set -euo pipefail
adb install -r "$RUNNER_TEMP/hear.apk"
adb install -r scratch/spoken/android/app/build/outputs/apk/debug/app-debug.apk
timeout 2700 python3 scratch/hear/android.py com.leptoskit.spoken hear \
	"back=until:Lists press wait:1500 until:Open_room_12 wait:1500 press wait:3000 key:BACK wait:3000 shot:back next" \
	"email=until:Fields press wait:1500 until:Email next press wait:2500 ime type:ada wait:1500 ime key:ENTER wait:2500 ime next" \
	"password=until:Fields press wait:1500 until:Password next press wait:2500 ime type:abc wait:1500 ime key:ENTER wait:2500 ime next" \
	"silent=until:Open press wait:1500 until:Trip next shot:silent next tree"
