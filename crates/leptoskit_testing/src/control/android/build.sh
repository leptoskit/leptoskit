#!/bin/sh
# Compiles `Screen.java` into `screen.dex`, which the crate includes. Run it
# after every change to the source; it needs a JDK and an Android SDK.
set -eu
cd "$(dirname "$0")"
sdk=${ANDROID_HOME:?set ANDROID_HOME to an Android SDK}
latest() { find "$sdk/$1" -mindepth 1 -maxdepth 1 -name "$2" | sort -V | tail -1; }
library=$(latest platforms 'android-3[0-9]')/android.jar
classes=$(mktemp -d)
trap 'rm -rf "$classes"' EXIT
javac --release 8 -Xlint:-options -classpath "$library" -d "$classes" Screen.java
"$(latest build-tools '3*')/d8" --release --min-api 21 --lib "$library" --output "$classes" "$classes"/dev/leptoskit/*.class
mv "$classes/classes.dex" screen.dex
ls -l screen.dex
