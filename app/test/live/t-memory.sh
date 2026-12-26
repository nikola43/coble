#!/bin/bash
# Memory (phys_footprint, WebKit helpers included), idle CPU and closing of the release app. Driven through its own menu, without taking the focus.
S=$(cd "$(dirname "$0")" && pwd); pids() { python3 -I $S/mem.py list | tr ' ' '\n' | sort; }
ax() { osascript -e "tell application \"System Events\" to tell (first process whose unix id is $P) to $1" 2>&1; }
cpu() { ps -o time= -p $(echo $P $W | tr ' ' ,) | awk -F: '{s+=$1*60+$2} END {print s}'; }
show() { echo "$1: $(python3 -I $S/mem.py sum $P $W | tr '\n' ' ')"; }
bash $S/release.sh prepare $S/repo/app/src-tauri/target/Coble.app; $S/d.sh start harbour api >/dev/null
before=$(pids); bash $S/release.sh start; sleep 12; P=$(pgrep -f "$S/CobleRelease.app/Contents/MacOS/coble-app"); W=$(comm -13 <(echo "$before") <(pids) | grep -vx "$P" | tr '\n' ' ')
[ "$(ax "count windows")" = 1 ] || { echo "FAIL: no window to close. Is the screen locked, or the window on another desktop?"; bash $S/release.sh stop; exit 1; }
echo "app $P, helpers: $(ps -o comm= -p $(echo $W | tr ' ' ,) | xargs -n1 basename | tr '\n' ' ')"
show "window open, 12 s after the start"
a=$(cpu); sleep 15; b=$(cpu); echo "CPU while nothing happens: $(echo "($b - $a) * 100 / 15" | bc -l | cut -c1-5) %"
for item in Volumes Images Builds Networks Pods Services Machines Overview Commands Devices Containers; do ax "click menu item \"$item\" of menu 1 of menu bar item \"View\" of menu bar 1" >/dev/null; sleep 1.2; done; sleep 6
show "after a visit to all pages"
r=$(ax 'click (first button of window 1 whose subrole is "AXCloseButton")'); case $r in *error*) echo "FAIL: the window can't be closed from here, it may be on another desktop: $r"; bash $S/release.sh stop; exit 1;; esac; sleep 4; left=$(for w in $W; do kill -0 $w 2>/dev/null && ps -o comm= -p $w | xargs basename; done | tr '\n' ' '); echo "helpers left after closing: ${left:-none}"
W=$(for w in $W; do kill -0 $w 2>/dev/null && echo $w; done | tr '\n' ' '); sleep 8; show "window closed"
a=$(cpu); sleep 15; b=$(cpu); echo "CPU while closed: $(echo "($b - $a) * 100 / 15" | bc -l | cut -c1-5) %"; echo "in front now: $(bash $S/app.sh front)"
bash $S/release.sh stop
