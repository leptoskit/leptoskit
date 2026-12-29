#!/bin/bash
# Temporary: the page in the emulator's Chrome.
bash setup/scripts/android_settle.sh emulator-5554
(cd setup/device-evals/try && python3 -m http.server 8795 --bind 127.0.0.1 > /dev/null 2>&1 &)
adb root; sleep 3; adb wait-for-device
adb shell 'echo "chrome --disable-fre --no-default-browser-check --no-first-run" > /data/local/tmp/chrome-command-line; am set-debug-app --persistent com.android.chrome'
adb reverse tcp:8795 tcp:8795
adb shell am start -a android.intent.action.VIEW -d http://127.0.0.1:8795/ com.android.chrome; sleep 15
bash setup/device-evals/try/twice.sh emulator-5554 target/debug/lk
