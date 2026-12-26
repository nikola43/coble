#!/bin/bash
# Makes a folder with a test engine of its own, example containers and the scripts from here. It never touches your engine,
# ~/.docker or ~/.kube. Needs a Docker command, `make`, and about 60 MB of downloads.
# usage: setup.sh <folder> [tar with images, instead of downloading them]
#        then for example: bash <folder>/t-bulk.sh   and at the end: bash <folder>/engine.sh off
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); mkdir -p "$1"; S=$(cd "$1" && pwd); A=$S/CobleTest.app/Contents
[ ${#S} -lt 80 ] || { echo "The path is too long for a Unix socket: $S" >&2; exit 1; }
mkdir -p "$S"/{apphome/guest,appbin,shots,dockercfg/cli-plugins} "$A/MacOS" "$A/Resources"; ln -sfn "$(cd "$here/../../.." && pwd)" "$S/repo"
cp "$here"/* "$S/"; install -m 755 "$S/repo/target/release/coble" "$S/appbin/"; cp -c "$S"/repo/out/{Image,rootfs.erofs} "$S/apphome/guest/"
for p in buildx compose; do for d in ~/.docker/cli-plugins /opt/homebrew/lib/docker/cli-plugins /usr/local/lib/docker/cli-plugins; do [ ! -e "$d/docker-$p" ] || { ln -sf "$d/docker-$p" "$S/dockercfg/cli-plugins/"; break; }; done; done
[ -e "$S/apphome/config.json" ] || echo '{"subnet":"192.168.218","memory_mib":3072,"cpus":4,"idle_secs":0}' > "$S/apphome/config.json"
swiftc -O "$S/windows.swift" -o "$S/windows"
cat > "$A/Info.plist" <<XML
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>coble-app</string><key>CFBundleIdentifier</key><string>dev.coble.app.test</string>
  <key>CFBundleName</key><string>Coble Test</string><key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
XML
# In place of the real command, whose "up" would add a login item and a Docker context for you.
cat > "$A/MacOS/coble" <<'SH'
#!/bin/bash
S=$(cd "$(dirname "$0")/../../.." && pwd); export COBLE_HOME=$S/apphome
case $1 in
 up) for i in $(seq 80); do curl -s -m 5 --unix-socket $COBLE_HOME/docker.sock http://x/_ping 2>/dev/null | grep -q OK && exit; sleep .1; done; exit 1;;
 down) exec $S/appbin/coble down;;
esac
SH
chmod +x "$A/MacOS/coble" "$S"/*.sh
bash "$S/engine.sh" on; for i in $(seq 50); do [ -S "$S/apphome/docker.sock" ] && break; sleep .1; done
d() { "$S/d.sh" "$@" >/dev/null; }
[ -z "${2:-}" ] || d load -i "$2"
if ! "$S/d.sh" inspect harbour >/dev/null 2>&1; then
  d run -d --name api -p 8452:80 nginx:alpine; d run --name finished alpine:3.25 true
  p=(--label com.docker.compose.project=harbour-shop --network harbour-shop_default)
  d network create --label com.docker.compose.project=harbour-shop harbour-shop_default
  d run -d "${p[@]}" --name harbour-shop-web-1 --label com.docker.compose.service=web nginx:alpine
  d run -d "${p[@]}" --name harbour-shop-worker-1 --label com.docker.compose.service=worker alpine:3.25 sh -c 'while :; do echo working; sleep 2; done'
  "$S/app.sh" build; "$S/app.sh" start
  "$S/app.sh" js "$(cat "$S/steps.js"); await nav('machines'); await until(()=>document.body.dataset.engine==='running'); document.querySelector('[aria-label=\"New Machine\"]').click(); await wait(150); fill({ name: 'harbour', distro: 'alpine-3.24', published: '8460:8000' }); submit(); await until(()=>!document.querySelector('dialog')||problem(), 170000); return problem() ?? 'the machine harbour is there'"; echo
  "$S/app.sh" stop
fi
"$S/d.sh" ps -a --format '{{.Names}}: {{.Status}}'
