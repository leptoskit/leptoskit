#!/usr/bin/env bash
# build.sh <out.apk>: builds the voice with the SDK's own tools.
set -euo pipefail
cd "$(dirname "$0")"
out=$(realpath -m "$1")
work=$(mktemp -d)
tools="$ANDROID_HOME/build-tools/36.0.0"
jar="$ANDROID_HOME/platforms/android-36/android.jar"
"$tools/aapt2" compile --dir res -o "$work/res.zip"
"$tools/aapt2" link -I "$jar" --manifest AndroidManifest.xml -o "$work/bare.apk" "$work/res.zip"
javac -source 17 -target 17 -classpath "$jar" -d "$work/classes" src/dev/leptoskit/hear/*.java
(cd "$work" && "$tools/d8" --lib "$jar" --output "$work" $(find classes -name "*.class" | tr "\n" " ") && zip -q bare.apk classes.dex)
"$tools/zipalign" -f 4 "$work/bare.apk" "$work/aligned.apk"
keytool -genkeypair -keystore "$work/key.jks" -storepass scratch -keypass scratch -alias key -keyalg RSA -dname CN=scratch >/dev/null 2>&1
"$tools/apksigner" sign --ks "$work/key.jks" --ks-pass pass:scratch --out "$out" "$work/aligned.apk"
