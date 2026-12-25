#!/usr/bin/env bash
# Installs the app on the running emulator or phone, tries it, and saves pictures of it.
# Usage: smoke-test.sh app.apk folder-for-pictures
set -euo pipefail
apk=$1 out=$2 app=io.github.mobereal.watersim
mkdir -p "$out"
# Whatever went wrong should be in the output.
finish() {
    result=$?
    set +e
    adb logcat -d > "$out/logcat.txt"
    adb logcat -d -s RustStdoutStderr
    if [ $result != 0 ]; then
        adb devices
        adb logcat -d -b crash | tail -60
        # Why the system started, closed or restarted it, and everything it said itself.
        adb logcat -d -b events | grep -E "$app|wm_|am_(kill|proc|crash|anr)" | tail -60
        pids=$(grep -oE "Start proc [0-9]+:$app" "$out/logcat.txt" | grep -oE "[0-9]+" | paste -sd "|")
        grep -E "$app|lowmemorykiller|lmkd|died|ANR in|^[^ ]+ [^ ]+ +(${pids:-none}) " "$out/logcat.txt" | cut -c1-300 | tail -150
        adb logcat -d -b all | grep -m1 -B150 -A40 "wm_finish_activity.*$app" | cut -c1-300
    fi
    exit $result
}
trap finish EXIT

running() { adb shell pidof "$app" > /dev/null; }
picture() {
    running || { echo "The app isn't running ($1)"; exit 1; }
    adb exec-out screencap -p > "$out/$1.png"
}

# Waits for water in the vessel, up to two minutes: at least 3 % of the screen has to be clearly blue.
water() {
    for _ in {1..12}; do
        running || { echo "The app isn't running (waiting for water)"; exit 1; } # the wallpaper is blue too
        ! blue || return 0
        sleep 10
    done
    adb shell top -b -n 1 | head -15
    exit 1
}

blue() {
    adb exec-out screencap | python3 -c '
import struct, sys
raw = sys.stdin.buffer.read()
w, h = struct.unpack("<II", raw[:8])
pixels = raw[-w * h * 4:]
red, blue = pixels[0::4], pixels[2::4]
share = sum(b > r + 60 for r, b in zip(red, blue)) / (w * h)
print(f"Water covers {share:.1%} of the screen")
sys.exit(share < 0.03)'
}

# A freshly booted emulator is too busy for a minute or two to run any app properly.
for _ in {1..30}; do
    load=$(adb shell cat /proc/loadavg | cut -d. -f1)
    (( load >= 4 )) || break
    sleep 5
done
echo "Load before the test: $load"

adb install -r "$apk"
adb logcat -G 16M # keeps the first start in there
adb logcat -c
adb shell settings put secure immersive_mode_confirmations confirmed
adb shell am start -W -n "$app/.MainActivity"
sleep 10
water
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
sleep 5
water
picture returned

# A new wallpaper or theme changes the system's resources. Android restarts activities that don't expect
# that, which would close the app.
before=$(adb shell pidof "$app")
adb shell cmd overlay enable --user 0 com.android.internal.display.cutout.emulation.corner
sleep 8
echo "Restarted for the new theme:"
adb logcat -d -b events | grep "wm_relaunch.*80000000" || echo "nothing"
after=$(adb shell pidof "$app" || true)
if [[ $before != "$after" ]]; then
    echo "The app closed when the theme changed"
    exit 1
fi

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
sleep 10
water
picture restarted

# Other apps on the emulator crash now and then, so only this app's own messages count.
adb logcat -d > "$out/logcat.txt"
pids=$(grep -oE "Start proc [0-9]+:$app" "$out/logcat.txt" | grep -oE "[0-9]+" | paste -sd "|")
if grep -E "^[^ ]+ +[^ ]+ +($pids) " "$out/logcat.txt" | grep -E "FATAL EXCEPTION|panicked at|Fatal signal|MoBe Water Sim needs"; then
    echo "Something went wrong; see logcat.txt"
    exit 1
fi
