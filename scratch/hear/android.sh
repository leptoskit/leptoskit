#!/usr/bin/env bash
# Runs on a booted emulator: installs the voice and the app, and has TalkBack read it.
set -euo pipefail
adb install -r "$RUNNER_TEMP/hear.apk"
adb install -r scratch/spoken/android/app/build/outputs/apk/debug/app-debug.apk
timeout 2700 python3 scratch/hear/android.py com.leptoskit.spoken hear \
	"stops=until:Trip next*4 shot:stops" \
	"enter=until:Fields press wait:1500 until:Password next press wait:2000 type:abc wait:1500 key:ENTER wait:2500 next" \
	"done=until:Fields press wait:1500 until:Password next press wait:2000 type:abc wait:1500 shot:done1 tap:985:2210 wait:2500 shot:done2 next" \
	"radio=until:Press press wait:1500 until:Small next until:Day next" \
	"error=until:Fields press wait:1500 until:Send press wait:3500 next until:Send press wait:3500" \
	"city=until:Fields press wait:1500 until:City next press wait:2000 type:o wait:3000 next*4 press wait:2500 shot:picked next" \
	"filled=fill until:Fields press wait:1500 until:Send press wait:4000 filled shot:filled1 key:BACK wait:3000 filled shot:filled2 next until:Send press wait:4000 filled shot:filled3"
