#!/bin/bash
# app.sh build | start [args] | stop | js <code> | run <file.js> [args] | menu <id> | shot <name> [width] | front : drives the debug build of the app against the test engine, in the background
S=$(cd "$(dirname "$0")" && pwd); export COBLE_HOME=$S/apphome; A=$S/CobleTest.app
case $1 in
 build) cd $S/repo/app/src-tauri && nice -n 15 cargo build -j 4 2>&1 | grep -E "^(warning|error)" -A9 | head -${2:-40};;
 start) cp -c $S/repo/app/src-tauri/target/debug/coble-app $A/Contents/MacOS/coble-app; codesign -s - -f $A 2>/dev/null
   open -g -n --env COBLE_HOME=$COBLE_HOME --env COBLE_QUIET=1 --env BUILDX_CONFIG=$S/dockercfg/buildx --stderr $S/app.log $A --args "${@:2}"
   for i in $(seq 60); do sleep .1; [ "$(echo 'return 1' | nc -U $COBLE_HOME/app-probe.sock 2>/dev/null)" = 1 ] && { echo "app up"; exit; }; done; echo "no window (or not up)"; cat $S/app.log;;
 run) $S/d.sh start harbour api >/dev/null; bash $0 stop; bash $0 start "${@:3}"; bash $0 js "$(cat $S/steps.js); return 1" >/dev/null; bash $0 js < $S/$2; echo; bash $0 stop;;
 stop) pkill -f "$A/Contents/MacOS/coble-app"; sleep .3;;
 js) if [ -n "$2" ]; then printf '%s' "$2"; else cat; fi | nc -U $COBLE_HOME/app-probe.sock;;
 menu) printf 'menu %s' "$2" | nc -U $COBLE_HOME/app-probe.sock;;
 shot) id=$($S/windows "Coble Test" | awk '$2==0 && $9=="Coble" {print $1; exit}'); screencapture -x -o -l "$id" $S/shots/$2.png && sips -Z ${3:-1400} $S/shots/$2.png >/dev/null && echo "$S/shots/$2.png";;
 front) osascript -e 'tell application "System Events" to get name of first process whose frontmost is true';;
esac
