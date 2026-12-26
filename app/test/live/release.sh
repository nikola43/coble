#!/bin/bash
# release.sh prepare <Coble.app> | start [args] | stop : runs a copy of the release bundle, with the engine command replaced by the stub
S=$(cd "$(dirname "$0")" && pwd); A=$S/CobleRelease.app
case $1 in
 prepare) rm -rf $A; cp -cR "$2" $A; cp $S/CobleTest.app/Contents/MacOS/coble $A/Contents/MacOS/coble; plutil -replace CFBundleIdentifier -string dev.coble.app.test $A/Contents/Info.plist
   [ -n "$3" ] && cp -c "$3" $A/Contents/MacOS/coble-app; codesign -s - -f $A 2>/dev/null; echo ready;;
 start) open -g -n --env COBLE_HOME=$S/apphome --env COBLE_QUIET=1 --env BUILDX_CONFIG=$S/dockercfg/buildx --stderr $S/release-app.log $A --args "${@:2}";;
 stop) pkill -f "$A/Contents/MacOS/coble-app"; sleep .3;;
esac
