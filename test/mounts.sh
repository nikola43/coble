#!/bin/bash
# Checks that folders mounted from the Mac behave like local ones. Needs a running engine:
#   DOCKER_HOST=unix://$HOME/.coble/docker.sock test/mounts.sh
# Works in new folders of its own and removes them again. WHERE=/Volumes/... tests another disk.
set -u
image=alpine:3.25
ok=0; bad=0
check() { # name, expected output (lines joined by blanks), command in the container
  local got; got=$(docker exec "$box" sh -c "$3" 2>&1 | tr '\n' ' '); got=${got% }
  if [ "$got" = "$2" ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "FAIL $1: want '$2', got '$got'"; fi
}
same() { if [ "$2" = "$3" ]; then ok=$((ok+1)); else bad=$((bad+1)); echo "FAIL $1: want '$2', got '$3'"; fi; }
work=$(mktemp -d "${WHERE:-$HOME}/.coble-test.XXXXXX"); tmp=$(mktemp -d /tmp/coble-test.XXXXXX); var=$(mktemp -d)
trap 'docker rm -f "$box" >/dev/null 2>&1; kill $writer 2>/dev/null; rm -rf "$work" "$tmp" "$var"' EXIT
mkdir "$work/sub"; echo one >"$work/file"; echo keep >"$work/gone"; echo x >"$work/sub/deep"
echo tmp >"$tmp/f"; echo var >"$var/f"
box=$(docker run -d --rm -v "$work:/w" -v "$tmp:/t" -v "$var:/v" $image sh -c \
  'inotifyd - /w:cmdnyewMDu /w/sub:cmdnyewMDu /w/file:ce >>/tmp/events 2>&1 & sleep 600')
sleep 1
chmod 640 "$work/gone"; modes=$([ "$(stat -f %Lp "$work/gone")" = 640 ] && echo yes) # not on exFAT

# Other folders that people mount
check "/tmp" tmp 'cat /t/f'
check "TMPDIR" var 'cat /v/f'

# Changes on the Mac, with the old state cached in the container
docker exec "$box" sh -c 'cat /w/file /w/gone /w/sub/deep; ls -l /w /w/sub; cat /w/new; ls /w/newdir' >/dev/null 2>&1
echo two-longer >"$work/file"; echo hi >"$work/new"; mkdir "$work/newdir"; rm "$work/gone"; echo y >"$work/sub/deep2"; sleep 0.2
check modified two-longer 'cat /w/file'
check created hi 'cat /w/new'
check listing "file new newdir sub" 'ls /w'
check removed no 'test -e /w/gone && echo yes || echo no'
check nested "deep deep2" 'ls /w/sub'
mv "$work/new" "$work/moved"; chmod 755 "$work/file"; sleep 0.2
check renamed "hi no" 'cat /w/moved; test -e /w/new && echo yes || echo no'
[ "$modes" ] && check mode 755 'stat -c %a /w/file'
echo three >"$work/.tmp"; mv "$work/.tmp" "$work/file"; sleep 0.2
check "replaced, as editors do" three 'cat /w/file'
python3 - "$work/file" <<'PY'
import os, sys
st = os.stat(sys.argv[1])
open(sys.argv[1], "r+").write("THREE")
os.utime(sys.argv[1], ns=(st.st_atime_ns, st.st_mtime_ns))
PY
sleep 0.2
check "same size and date" THREE 'cat /w/file'
python3 -c "
import sys
for i in range(2000): open(f'{sys.argv[1]}/sub/b{i}','w').write(f'{i}\n')" "$work"; sleep 0.6
check "2000 at once" "2002 1999" 'ls /w/sub | wc -l; cat /w/sub/b1999'

# A log that a Mac process keeps open: macOS reports nothing until it closes the file
python3 -c "
import sys, time
f = open(sys.argv[1], 'w')
for i in range(1, 9): f.write(f'line{i}\n'); f.flush(); time.sleep(1.5)" "$work/log" & writer=$!
sleep 0.5; check "log, first line" line1 'cat /w/log'
sleep 2.7; got=$(docker exec "$box" sh -c 'cat /w/log | wc -l'); same "log still being written" yes "$([ "$got" -ge 2 ] && echo yes || echo "$got lines")"

# inotify: one event per change on the Mac, and no echo of the container's own changes
docker exec "$box" sh -c 'echo a >/w/own; sleep 0.3'
same "own changes" "c n w" "$(docker exec "$box" sh -c "grep own /tmp/events | cut -c1 | sort | tr '\n' ' '" | sed 's/ $//')"
check "events from the Mac" "yes yes" "for e in 'n./w.moved\|y./w.moved' 'c./w.file'; do grep -q \"\$e\" /tmp/events && echo yes || echo no; done"

# Any user may work in a mount, sees itself as the owner, and is still held to the mode
docker exec -u 65534 "$box" sh -c 'cd /w && echo n >nobody && mkdir nd && ln -s nobody ln && echo m >>file' 2>&1
check "hard link, or a plain no" yes 'ln /w/nobody /w/hard 2>&1 | grep -v "Operation not permitted"; [ -f /w/hard ] || ! ln /w/nobody /w/hard 2>/dev/null; echo yes'
check "owner is whoever looks" "65534 0" "stat -c %u /w/nobody >/tmp/a; su nobody -s /bin/sh -c 'stat -c %u /w/nobody'; stat -c %u /w/nobody"
same "files on the Mac are yours" "$(id -u)" "$(stat -f %u "$work/nobody")"
docker exec "$box" sh -c 'echo r >/w/ro; chmod 400 /w/ro'
[ "$modes" ] && same "read-only holds" "yes" "$(docker exec -u 65534 "$box" sh -c 'echo x >>/w/ro' 2>&1 | grep -q 'denied' && echo yes)"
check "existing names" "File exists File exists" "(set -C; echo x >/w/file) 2>&1 | grep -o 'File exists\|existing' | sed s/existing/File\ exists/; mkdir /w/sub 2>&1 | grep -o 'File exists'"

# Files stay usable after they are deleted or replaced
check "deleted while open" "data" 'echo data >/w/o; exec 3</w/o; rm /w/o; cat <&3'
check "replaced while open" "old new" 'echo old >/w/o; exec 3</w/o; echo new >/w/o2; mv /w/o2 /w/o; cat - /w/o <&3'
echo "$ok passed, $bad failed"
[ $bad = 0 ]
