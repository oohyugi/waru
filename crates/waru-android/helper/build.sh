#!/bin/sh
# Rebuilds waru-helper.jar (dex) from src/. The jar is committed and embedded into
# waru-android with include_bytes!, so cargo builds do not need the Android SDK.
# Requires: JDK 11+, Android SDK build-tools (d8) and platform android-34+.
set -eu
cd "$(dirname "$0")"
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
BUILD_TOOLS="$SDK/build-tools/$(ls "$SDK/build-tools" | sort -V | tail -1)"
PLATFORM="$SDK/platforms/android-36/android.jar"
[ -f "$PLATFORM" ] || PLATFORM="$(ls -d "$SDK"/platforms/android-3[4-9]*/android.jar | sort -V | tail -1)"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
javac --release 11 -nowarn -cp "$PLATFORM" -d "$WORK/classes" $(find src -name '*.java')
"$BUILD_TOOLS/d8" --release --min-api 26 --lib "$PLATFORM" --output "$WORK/waru-helper.jar" \
  $(find "$WORK/classes" -name '*.class')
cp "$WORK/waru-helper.jar" waru-helper.jar
echo "built $(pwd)/waru-helper.jar ($(wc -c < waru-helper.jar) bytes)"
