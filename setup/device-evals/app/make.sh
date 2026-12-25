#!/bin/sh
# Builds the LeptosKit app that the `kit` tasks use and installs it: the project
# that `lk new` makes, with the screens in `routes/`.
#
#   setup/device-evals/app/make.sh <lk> ios-simulator|android <device> <directory>
set -eu
lk=$1
platform=$2
device=$3
directory=$4
here=$(cd "$(dirname "$0")" && pwd)
project=$directory/trail_maps

[ -d "$project" ] || "$lk" new "$project" --sdk-path "$(cd "$here/../../.." && pwd)"
cd "$project"
rm -f trail_maps_app/src/routes/kit.rs trail_maps_app/src/routes/platforms.rs
cp "$here"/routes/*.rs trail_maps_app/src/routes/
"$lk" routes
"$lk" native build "$platform"

package=$(find .leptoskit android ios -name '*.app' -path '*imulator*' -o -name '*-debug.apk' | head -1)
echo "$project/$package"
"$lk" device install "$package" --device "$device"
