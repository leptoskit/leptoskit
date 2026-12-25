#!/usr/bin/env bash
# Runs on a booted emulator: installs the voice and the app, and has TalkBack read it.
set -euo pipefail
adb install -r "$RUNNER_TEMP/hear.apk"
adb install -r scratch/spoken/android/app/build/outputs/apk/debug/app-debug.apk
timeout 2700 python3 scratch/hear/android.py com.leptoskit.spoken hear \
	"back=until:Lists press wait:1500 until:Open_room_12 press wait:3000 key:BACK wait:3000 shot:back next" \
	"stops=until:Open press wait:1500 until:Trip next*4 shot:stops" \
	"away=until:Press press wait:1500 until:Wi-Fi press wait:1500 until:Lists press wait:1500 next until:Last_action" \
	"focus=until:Fields press wait:1500 until:Email press wait:1500 type:ada wait:1500 key:ENTER wait:2500 next"
