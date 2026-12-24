#!/usr/bin/env bash
# Installs the app on the running emulator or phone, tries it, and saves pictures of it.
# Usage: smoke-test.sh app.apk folder-for-pictures
set -euo pipefail
apk=$1 out=$2 app=io.github.mobereal.watersim
mkdir -p "$out"
trap 'adb logcat -d > "$out/logcat.txt"' EXIT

running() { adb shell pidof "$app" > /dev/null; }
picture() {
    running || { echo "The app isn't running ($1)"; exit 1; }
    adb exec-out screencap -p > "$out/$1.png"
}

adb install -r "$apk"
adb logcat -c
adb shell settings put secure immersive_mode_confirmations confirmed
adb shell am start -W -n "$app/.MainActivity"
sleep 40 # emulators draw slowly
picture start

# Tilt it, if this is an emulator.
if adb emu sensor set acceleration 4.9:8.5:0 > /dev/null; then
    sleep 10
    picture tilted
    adb emu sensor set acceleration 0:9.81:0
fi

# Turn the cube, leave the app and come back.
adb shell input swipe 200 900 800 900 600
adb shell input keyevent HOME
sleep 3
adb shell am start -W -n "$app/.MainActivity"
sleep 10
picture returned

# Back leaves the app.
adb shell input keyevent BACK
sleep 8
front=$(adb shell dumpsys activity activities | grep "ResumedActivity" || true)
echo "In front: $front"
if [[ -z $front || $front == *"$app"* ]]; then
    echo "Back didn't leave the app"
    exit 1
fi

# A fresh start remembers the settings.
adb shell am force-stop "$app"
adb shell am start -W -n "$app/.MainActivity"
sleep 25
picture restarted

if adb logcat -d | grep -E "FATAL EXCEPTION|panicked at|Fatal signal|MoBe Water Sim needs"; then
    echo "Something went wrong; see logcat.txt"
    exit 1
fi
