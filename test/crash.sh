#!/bin/bash
# Kills the engine during heavy writes, again and again, and stops it cleanly under the same load. Each time
# the whole disk is checked: the file system by e2fsck, and everything that was synced by its checksums.
#   test/crash.sh [rounds]      Needs DOCKER_HOST: any engine that has the image alpine:3.25.
cd "$(dirname "$0")/.." || exit 1
coble=$PWD/target/release/coble rounds=${1:-10} failed=0
t=$(mktemp -d /private/tmp/coble-crash.XXXXXX) # one engine is tortured, the other one checks its disk
trap 'kill $(jobs -p) 2>/dev/null; wait 2>/dev/null; rm -rf "$t"' EXIT
start() {
  COBLE_HOME=$t/$1 "$coble" daemon >> "$t/$1.log" 2>&1 & pid=$!
  for _ in $(seq 200); do docker -H "unix://$t/$1/docker.sock" version >/dev/null 2>&1 && return; sleep 0.05; done
  echo "WRONG the engine does not start"; tail -5 "$t/$1.log"; exit 1
}
d() { docker -H "unix://$t/a/docker.sock" "$@"; }
mkdir "$t/a" "$t/b"
echo '{"idle_secs": 0, "subnet": "192.168.222"}' > "$t/a/config.json"
echo '{"idle_secs": 0, "subnet": "192.168.223", "shares": ["/private/tmp"]}' > "$t/b/config.json"
start b; start a
docker save alpine:3.25 | d load -q >/dev/null

for i in $(seq "$rounds"); do
  # Files come and go, a database-like file is synced after each write, a folder of checked files grows.
  d run -d --name load -v load:/v alpine:3.25 sh -c '
    for n in 1 2 3 4; do while :; do cp -r /usr /lib /etc /v/t$n; rm -r /v/t$n; done & done
    while :; do dd if=/dev/urandom of=/v/log bs=16k count=200 oflag=sync conv=notrunc; done 2>/dev/null &
    mkdir -p /v/kept; k=$(ls /v/kept | wc -l)
    while :; do
      k=$((k + 1)); head -c $((k * 7919 % 300000)) /dev/urandom > /v/kept/$k; sha256sum /v/kept/$k >> /v/sums.new; sync
      cp /v/sums.new /v/sums.next; sync; mv /v/sums.next /v/sums; sync
    done' >/dev/null
  sleep "2.$((RANDOM % 10))"
  if [ $((i % 3)) = 0 ]; then how="clean stop"; kill "$pid"; else how="kill -9"; kill -9 "$pid"; fi
  wait "$pid" 2>/dev/null
  # On a clone, so that the real disk stays as the engine left it. "-p" does what mounting does: it plays back
  # the journal. After that there must be nothing left to repair.
  cp -c "$t/a/data.img" "$t/check.img"
  found=$(COBLE_HOME=$t/b "$coble" shell sh -c "e2fsck -p $t/check.img >/dev/null 2>&1; e2fsck -fn $t/check.img 2>&1; echo \"exit \$?\"" </dev/null)
  rm "$t/check.img"
  start a
  sums=$(d run --rm -v load:/v alpine:3.25 sh -c 'sha256sum -c /v/sums 2>&1 | grep -vc ": OK$"; wc -l < /v/sums' | tr '\n' ' ')
  d rm -f load >/dev/null
  if [[ $found == *"exit 0" && $sums == "0 "* ]]; then echo "ok    round $i, $how: ${sums#0 }synced files, file system clean"
  else echo "WRONG round $i, $how: $sums"; tail -8 <<< "$found"; failed=1; fi
done
exit $failed
