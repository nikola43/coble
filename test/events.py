#!/usr/bin/env python3
"""No change on the Mac may go unnoticed while other containers come and go: each one with a mount
changes what the engine follows. DOCKER_HOST=unix://... test/events.py [rounds]"""
import os, pathlib, random, shutil, subprocess, sys, tempfile, time

ROUNDS = int(sys.argv[1]) if len(sys.argv) > 1 else 40
IMAGE = "alpine:3.25"
work = pathlib.Path(tempfile.mkdtemp(prefix=".coble-test.", dir=pathlib.Path.home()))
docker = lambda *a: subprocess.run(["docker", *a], capture_output=True, text=True, check=True).stdout
try:
    (work / "w").mkdir()
    box = docker("run", "-d", "--rm", "-v", f"{work}/w:/w", IMAGE, "sh", "-c",
                 "inotifyd - /w:nyMDcw >/tmp/events 2>&1 & sleep 600").strip()
    time.sleep(1)
    others = []
    for i in range(ROUNDS):
        (work / f"other{i}").mkdir()
        others.append(subprocess.Popen(["docker", "run", "--rm", "-v", f"{work}/other{i}:/x", IMAGE, "true"],
                                       stdout=subprocess.DEVNULL))
        for k in range(8):
            (work / "w" / f"f{i}-{k}").write_text("x")
            time.sleep(random.uniform(0, 0.04))
    for other in others:
        other.wait()
    time.sleep(1.5)
    seen = {line.split("\t")[-1] for line in docker("exec", box, "cat", "/tmp/events").splitlines()}
    listed = set(docker("exec", box, "ls", "/w").split())
    want = {f"f{i}-{k}" for i in range(ROUNDS) for k in range(8)}
    docker("rm", "-f", box)
    print(f"{len(want)} files: {len(want - seen)} without an event, {len(want - listed)} not in the listing")
    print("missing:", *sorted(want - seen)[:12]) if want - seen else None
    sys.exit(bool(want - seen or want - listed))
finally:
    shutil.rmtree(work)
