#!/bin/sh
# Runs inside a container: files.sh <dir on the disk under test> [article]. Prints "<test> <milliseconds>".
# A 61 MB archive of 20,000 files of 0.5 to 4 KB, as in the article that compare.py names.
# 20,000 small files is what `pnpm install`, `git status` and most builds look like to a disk.
set -e
d=$1/coble-bench-$$; mkdir -p "$d" && cd "$d"
trap 'cd / && rm -rf "$d"' EXIT
now() { read -r up _ </proc/uptime; echo "${up%.*}${up#*.}0"; }
t() { name=$1; shift; s=$(now); "$@" >/dev/null 2>&1 || true; echo "$name $(($(now) - s))"; }

if [ ! -f /tmp/tree.tar ]; then # built on the container's own disk, not the one under test
  mkdir -p /tmp/tree && cd /tmp/tree
  awk 'BEGIN { while (length(text) < 4096) text = text "module.exports.value" length(text) " = 1;\n"
       for (i = 0; i < 20000; i++) { dir = "d" int(i / 100); if (i % 100 == 0) system("mkdir -p " dir)
       f = dir "/f" i ".js"; printf "%s", substr(text, 1, 512 + i * 7919 % 3585) > f; close(f) } }'
  tar cf /tmp/tree.tar . && cd "$d"
fi
if [ "$2" = article ]; then # its own form of these tests
  t extract_20k tar xf /tmp/tree.tar
  t find_20k find .
  t delete_20k rm -rf ./*
  t write_1g dd if=/dev/zero of=big bs=1M count=1024 conv=fsync
  mkdir /tmp/own && cd /tmp/own
  t inside_extract_20k tar xf /tmp/tree.tar
  t inside_write_1g dd if=/dev/zero of=big bs=1M count=1024 conv=fsync
  exit
fi
t extract_20k tar xf /tmp/tree.tar
t stat_20k find . -type f -size +1
t stat_20k_again find . -type f -size +1
t read_20k grep -r nothing-matches-this .
t copy_20k cp -r . ../coble-bench-$$/copy
t delete_40k rm -rf ./*
t write_1g dd if=/dev/zero of=big bs=1M count=1024 conv=fsync
t read_1g_cached dd if=big of=/dev/null bs=1M
