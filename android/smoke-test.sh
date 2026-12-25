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

adb logcat -G 16M
adb shell settings put secure immersive_mode_confirmations confirmed
bad=0
for n in {1..70}; do
    if true; then adb uninstall "$app" > /dev/null || true; adb install -r "$apk" > /dev/null; else adb shell am force-stop "$app"; fi
    adb logcat -c || true
    for _ in 1 2 3 4 5 6; do adb shell 'timeout 4 sh -c "while :; do :; done"' & done 2> /dev/null
    adb shell am start -W -n "$app/.MainActivity" | grep -E "State|Total" | tr '\n' ' '
    wait
    if adb shell pidof "$app" > /dev/null; then echo "$n fine"; else
        bad=$((bad + 1)); echo "=== $n closed"
        adb logcat -d -b all > "$out/$n.txt"
        pid=$(grep -oE "Start proc [0-9]+:$app" "$out/$n.txt" | tail -1 | grep -oE "[0-9]+" | head -1)
        grep -E "^[^ ]+ +[^ ]+ +$pid |MoBeWaterSim|wm_.*$app|$pid.*(died|kill)|am_proc.*$app|Force.*$app|liblog" "$out/$n.txt" | cut -c1-260 | tail -110
    fi
done
echo "closed $bad times"
exit $((bad > 0))
