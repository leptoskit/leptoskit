#!/bin/sh
# Compiles `Screen.java` and the classes beside it into `screen.dex`, which the
# crate includes. Run it after every change to them; it needs a JDK and an
# Android SDK.
set -eu
cd "$(dirname "$0")"
sdk=${ANDROID_HOME:?set ANDROID_HOME to an Android SDK}
latest() { find "$sdk/$1" -path "$2" | sort -V | tail -1; }
library=$(latest platforms '*/android-3*/android.jar')
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
javac --release 8 -Xlint:-options -classpath "$library" -d "$classes" ./*.java
"$(latest build-tools '*/3*/d8')" --release --min-api 21 --lib "$library" --output "$classes" "$classes"/dev/leptoskit/*.class
mv "$classes/classes.dex" screen.dex
ls -l screen.dex
