#!/bin/bash
# mounts.sh on disks that are not APFS, or not like the Mac's own: in small images made for this.
#   DOCKER_HOST=unix://... test/disks.sh
cd "$(dirname "$0")/.." || exit 1
dir=$(mktemp -d) || exit 1
trap 'for v in "$dir"/*.dmg; do hdiutil detach -quiet -force "/Volumes/$(basename "$v" .dmg)"; done; rm -r "$dir"' EXIT
for fs in ExFAT "MS-DOS FAT32" HFS+ "Case-sensitive APFS"; do
  name=COBLE$(tr -dc '[:alnum:]' <<<"$fs" | tail -c 5 | tr '[:lower:]' '[:upper:]')
  hdiutil create -quiet -size 300m -fs "$fs" -volname "$name" "$dir/$name.dmg"
  hdiutil attach -quiet -nobrowse "$dir/$name.dmg"
done
sleep "${SETTLE:-0}"
for image in "$dir"/*.dmg; do
  name=$(basename "$image" .dmg)
  (WHERE=/Volumes/$name test/mounts.sh >"$dir/$name.log" 2>&1; echo "$name: $? $(grep -E 'FAIL|passed' "$dir/$name.log")") &
done | sed 's/: 0 /: ok, /; s/: 1 /: WRONG /' | tee "$dir/all"
! grep -q WRONG "$dir/all"
