#!/bin/bash
# engine.sh on|off : runs the test engine under launchd, as `coble up` would, but with a label of its own and without a login item or Docker context.
S=$(cd "$(dirname "$0")" && pwd); L=dev.coble.apptest; export COBLE_HOME=$S/apphome
case $1 in
 on) cat > $S/apptest.plist <<XML
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$L</string>
  <key>ProgramArguments</key><array><string>$S/appbin/coble</string><string>daemon</string></array>
  <key>EnvironmentVariables</key><dict><key>COBLE_HOME</key><string>$COBLE_HOME</string><key>MallocLargeCache</key><string>0</string></dict>
  <key>Sockets</key><dict><key>docker</key><dict><key>SockPathName</key><string>$COBLE_HOME/docker.sock</string><key>SockPathMode</key><integer>384</integer></dict></dict>
  <key>ProcessType</key><string>Interactive</string><key>ThrottleInterval</key><integer>1</integer>
  <key>StandardErrorPath</key><string>$S/app-engine.log</string>
</dict></plist>
XML
   rm -f $COBLE_HOME/docker.sock; launchctl bootstrap gui/$UID $S/apptest.plist && echo "job loaded";;
 off) $S/appbin/coble down; launchctl bootout gui/$UID/$L; rm -f $S/apptest.plist $COBLE_HOME/docker.sock; launchctl print gui/$UID/$L >/dev/null 2>&1 && echo "STILL LOADED" || echo "job removed";;
esac
