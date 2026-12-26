#!/usr/bin/env bash
# Temporary: updates 0.5.9 to the published 0.6.0.
apk=$1 app=io.github.mobereal.watersim
picture() { adb exec-out screencap -p > "$1.png"; python3 -m pip -q install pillow >/dev/null 2>&1
 python3 -c "from PIL import Image;i=Image.open('$1.png').convert('RGB');i.thumbnail((400,800));i.save('$1.jpg',quality=45)"
 echo "PICTURE $1 $(base64 -w0 "$1.jpg")"; }
version() { adb shell dumpsys package $app | grep versionName; }
tap() { adb shell uiautomator dump /sdcard/u.xml >/dev/null 2>&1
 adb shell cat /sdcard/u.xml | python3 -c "
import re,sys
s=sys.stdin.read(); print(re.findall(r'text=\"([^\"]+)\"',s),file=sys.stderr)
m=re.search(r'text=\"(?:$1)\"[^>]*bounds=\"\[(\d+),(\d+)\]\[(\d+),(\d+)\]',s)
if m: a,b,c,d=map(int,m.groups()); print((a+c)//2,(b+d)//2)" > at; [ -s at ] && adb shell input tap $(cat at); }
for _ in {1..30}; do (( $(adb shell cat /proc/loadavg | cut -d. -f1) < 4 )) && break; sleep 5; done
for _ in {1..24}; do r=$(adb shell ping -c1 -W1 api.github.com 2>&1); echo "$r" | grep -q "PING" && break; sleep 5; done; echo "$r"
adb install -r "$apk"; version
adb shell settings put secure immersive_mode_confirmations confirmed
adb shell am start -W -n $app/.MainActivity
sleep 40; picture offer
for y in 101 113 125 137 149 161; do adb shell input swipe $((117*1080/411)) $((y*1080/411)) $((117*1080/411)) $((y*1080/411)) 150; sleep 1; done
sleep 3; picture pressed
sleep 20; picture asked
adb shell dumpsys activity activities | grep ResumedActivity
tap Settings; sleep 4; picture settings
tap "Allow from this source|Allow permission"; sleep 10
stack() { echo "STACK $1"; adb shell dumpsys activity activities | grep -E "Hist +#|ResumedActivity|mCurrentFocus"; }
stack before-back
for i in 1 2 3 4; do adb shell dumpsys activity activities | grep -q "topResumedActivity.*settings" || break
 adb shell input keyevent BACK; sleep 6; stack back$i; done
adb logcat -d -b events | grep -E "wm_|am_" | tail -50
adb logcat -d | grep -iE "PackageInstaller|InstallStart|spa|unknown" | tail -40
picture allowed
pid=$(adb shell pidof $app); echo "app pid: $pid"
tap Update || tap Install; sleep 30; picture installed; version
tap Open; sleep 15; picture opened; adb shell dumpsys activity activities | grep ResumedActivity
adb logcat -d -s RustStdoutStderr MoBeWaterSim AndroidRuntime | tail -60
version | grep -q 0.6.0
