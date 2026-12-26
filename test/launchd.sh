#!/bin/bash
# The whole life of an installed engine: up, sleep, wake, a hard kill during writes, down, uninstall.
# In a home folder of its own, out/launchd, so it touches neither your ~/.docker nor your
# ~/Library/LaunchAgents. The folder stays for the next run: this script never deletes one.
#   test/launchd.sh [docker host to copy the alpine image from]
cd "$(dirname "$0")/.." || exit 1
coble=$PWD/target/release/coble from=${1:-unix://$HOME/.coble/docker.sock}
launchctl print "gui/$UID/dev.coble.daemon" >/dev/null 2>&1 && { echo "Coble is installed here: not touching it"; exit 1; }
export HOME=$PWD/out/launchd; unset COBLE_HOME DOCKER_HOST
mkdir -p "$HOME/.coble" "$HOME/.docker"
echo '{"idle_secs": 5, "subnet": "192.168.219"}' > "$HOME/.coble/config.json"
: > "$HOME/.coble/daemon.log"; failed=0
ok() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "WRONG $1: ${2:-nothing} instead of $3"; failed=1; fi; }
now() { python3 -c 'import time; print(int(time.time() * 1000))'; }
d() { docker -c coble "$@"; }
engine() { pgrep -f "^$coble daemon" | while read -r p; do ps eww -o command= -p "$p" | grep -q "COBLE_HOME=$HOME" && echo "$p"; done; }
asleep() { for _ in $(seq 150); do [ -z "$(engine)" ] && echo yes && return; sleep 0.1; done; echo no; }
trap '"$coble" uninstall >/dev/null 2>&1' EXIT
: > "$HOME/.coble/daemon.json"

echo "      up: $("$coble" up)"
ok "a Docker context" "$(docker context inspect coble -f '{{.Endpoints.docker.Host}}')" "unix://$HOME/.coble/docker.sock"
docker -H "$from" save alpine:3.25 | d load -q >/dev/null
ok "runs a container" "$(d run --rm alpine:3.25 echo hi)" hi
ok "up again changes nothing" "$("$coble" up | grep -c Ready)" 1
d run -d --name busy alpine:3.25 sleep 1000 >/dev/null; sleep 8
ok "stays awake for a container" "$(d ps -q | wc -l | tr -d ' ')" 1
d rm -f busy >/dev/null
ok "sleeps when idle" "$(asleep)" yes
ok "status does not wake it" "$("$coble" status | cut -d' ' -f1)$(engine)" asleep
s=$(now); ok "wakes for a client" "$(d version -f '{{.Server.Os}}')" linux; echo "      in $(($(now) - s)) ms"

# A power cut, as far as the disk can tell.
d run -d --name writer -v vol:/v alpine:3.25 sh -c 'i=0; while :; do i=$((i+1)); echo $i > /v/$i; [ $((i % 50)) = 0 ] && sync && echo $i > /v/synced && sync; done' >/dev/null
sleep 3; kill -9 "$(engine)"; ok "gone after kill -9" "$(asleep)" yes
ok "comes back after kill -9" "$(d version -f '{{.Server.Os}}')" linux
ok "what was synced is there" "$(d run --rm -v vol:/v alpine:3.25 sh -c 'n=$(cat /v/synced); i=1; while [ $i -le $n ]; do [ "$(cat /v/$i)" = $i ] || echo "lost $i"; i=$((i+1)); done; [ "$n" -gt 0 ] && echo all')" all
ok "the disk is clean" "$(grep -ac 'EXT4-fs error\|I/O error\|Corrupt' "$HOME/.coble/daemon.log")" 0
d rm -f writer >/dev/null; d volume rm vol >/dev/null

# The mark that Linux leaves on a file system with errors. Setting it like this also breaks the checksum.
"$coble" down; asleep >/dev/null; disk=$HOME/.coble/data.img
python3 -c 'import sys; f = open(sys.argv[1], "rb+"); f.seek(1082); f.write(b"\2")' "$disk"
ok "repairs a damaged disk" "$(d run --rm alpine:3.25 echo hi)" hi
ok "and says so" "$(grep -ac 'disk is damaged, repairing' "$HOME/.coble/daemon.log")" 1

d rm -f stopme >/dev/null 2>&1; d run -d --name stopme alpine:3.25 sh -c 'trap "echo bye; exit 0" TERM; while :; do sleep 0.1; done' >/dev/null
"$coble" down; ok "down stops the engine" "$(asleep)" yes
ok "containers were stopped cleanly" "$(d logs stopme 2>&1 | tail -1)" bye
job=gui/$UID/dev.coble.daemon; d start stopme >/dev/null; launchctl kill TERM "$job" # as macOS does before it shuts down
ok "a shutdown of the Mac stops the engine" "$(asleep)" yes
ok "and containers cleanly" "$(d logs stopme 2>&1 | grep -c bye)" 2

settings=$HOME/.coble/daemon.json
echo '{"log-driver": "local", "registry-mirrors": ["https://mirror.example"]}' > "$settings"; "$coble" down
ok "Docker's own settings" "$(d info -f '{{.LoggingDriver}} {{.RegistryConfig.Mirrors}}')" "local [https://mirror.example/]"
echo '{"hosts": ["tcp://0.0.0.0:2375"]}' > "$settings"; "$coble" down
ok "a mistake in them does not stop the engine" "$(d info -f '{{.LoggingDriver}}')" json-file
ok "and is in the log" "$(grep -ac 'daemon.json is ignored' "$HOME/.coble/daemon.log")" 1
: > "$settings"; "$coble" down

launchctl bootout "$job"; launchctl bootstrap "gui/$UID" "$HOME/Library/LaunchAgents/dev.coble.daemon.plist"; sleep 1
ok "a login starts no VM" "$("$coble" status | cut -d' ' -f1)" asleep
ok "and leaves no process" "$(asleep)" yes
ok "the next client starts it" "$(d version -f '{{.Server.Os}}')" linux
"$coble" uninstall >/dev/null
ok "uninstall removes the job" "$(launchctl print "gui/$UID/dev.coble.daemon" 2>&1 | grep -c state)" 0
ok "and the login item and context" "$(/bin/ls "$HOME/Library/LaunchAgents")$(docker context ls -q | grep coble)" ""
ok "and keeps the disk" "$(test -s "$disk" && echo yes)" yes
ok "two engines never share a disk" "$(python3 - "$coble" "$disk" <<'EOF'
import fcntl, subprocess, sys
fcntl.flock(disk := open(sys.argv[2]), fcntl.LOCK_EX)
print(subprocess.run([sys.argv[1], "daemon"], capture_output=True, text=True, timeout=20).stderr.count("another engine is using"))
EOF
)" 1
exit $failed
