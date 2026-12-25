#!/usr/bin/env bash
# Runs on a booted emulator: installs the voice and the app, and has TalkBack read it.
set -euo pipefail
adb install -r "$RUNNER_TEMP/hear.apk"
adb install -r scratch/spoken/android/app/build/outputs/apk/debug/app-debug.apk
timeout 2700 python3 scratch/hear/android.py com.leptoskit.spoken hear \
	"email=until:Fields press wait:1500 until:Email next press wait:2500 type:ada wait:1500 key:ENTER wait:2500 ime next" \
	"password=until:Fields press wait:1500 until:Password next press wait:2500 type:abc wait:1500 key:ENTER wait:2500 ime next" \
	"back=until:Lists press wait:1500 until:Open_room_12 wait:1500 press wait:3000 key:BACK wait:3000 next"
