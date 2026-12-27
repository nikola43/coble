#!/usr/bin/env python3
"""No change on the Mac may go unnoticed by programs that watch files. DOCKER_HOST=unix://... test/events.py [rounds]"""
import os, pathlib, random, shutil, subprocess, sys, tempfile, time

ROUNDS = int(sys.argv[1]) if len(sys.argv) > 1 else 40
IMAGE = "alpine:3.25"
COBLE = pathlib.Path(__file__).resolve().parent.parent / "target/release/coble"
work = pathlib.Path(tempfile.mkdtemp(prefix=".coble-test.", dir=pathlib.Path.home()))
docker = lambda *a: subprocess.run(["docker", *a], capture_output=True, text=True, check=True).stdout


def container(folder, watch, then):
    box = docker("run", "-d", "--rm", "--init", "-v", f"{folder}:/w", IMAGE, "sh", "-c",
                 f"inotifyd - {watch} >/tmp/events 2>&1 & {then}").strip()
    time.sleep(1)
    return box


def others_come_and_go():
    """Each container with a mount changes what the engine follows."""
    (work / "w").mkdir()
    box = container(work / "w", "/w:nyMDcw", "sleep 600")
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
    return sorted(want - seen) + sorted(want - listed)


def another_program_looks_first():
    """macOS reports a change some 10 ms late. A program that reads the files all the time finds it before that."""
    kinds = {"replaced": "yn", "written": "cw", "created": "yn", "moved": "yn", "removed": "d"}
    folder = work / "r"
    folder.mkdir()
    for i in range(ROUNDS):
        for kind in "replaced", "written", "removed":
            (folder / f"{kind}{i}").write_text("old")
    # Some programs watch the file, not its folder
    files = " ".join(f"/w/replaced{i}:D" for i in range(ROUNDS))
    box = container(folder, f"/w:nydcw {files}", "while :; do cat /w/* >/dev/null 2>&1; done")
    want = {f"D /w/replaced{i}" for i in range(ROUNDS)}
    for i in range(ROUNDS):
        for kind in kinds:
            file = folder / f"{kind}{i}"
            if kind == "removed":
                file.unlink()
            elif kind in ("replaced", "moved"):
                (work / "new").write_text("new")
                (work / "new").rename(file)
            else:
                file.write_text("new")
            want.add(f"{kinds[kind]} {file.name}")
            time.sleep(0.02)
    time.sleep(1)
    seen = set()
    for line in docker("exec", box, "cat", "/tmp/events").splitlines():
        events, path, *name = line.split("\t")
        seen |= {f"{k} {name[0]}" for k in kinds.values() if name and set(k) & set(events)} or {f"{events} {path}"}
    docker("rm", "-f", box)
    print(f"{len(want)} changes that another program saw first: {len(want - seen)} without an event")
    return sorted(want - seen)


def many_new_files():
    """For one new file in 170, macOS reports the attributes first and the file itself later."""
    folder = work / "n"
    folder.mkdir()
    box = container(folder, "/w:ny", "while :; do cat /w/* >/dev/null 2>&1; done")
    want = [f"f{i}" for i in range(ROUNDS * 50)]
    for i, name in enumerate(want):
        (folder / name).write_text("new")
        if i >= 400:  # long after the report: of a file that comes and goes at once, only the end is told
            (folder / want[i - 400]).unlink()
        time.sleep(0.003)
    time.sleep(1.5)
    seen = {line.split("\t")[-1] for line in docker("exec", box, "cat", "/tmp/events").splitlines()}
    docker("rm", "-f", box)
    print(f"{len(want)} new files in a folder that another program lists all the time: "
          f"{len(set(want) - seen)} without an event")
    return [name for name in want if name not in seen]


def after_a_rest():
    """Programs that watch single files, when Linux has thrown all names out of its memory that nobody uses."""
    folder = work / "a" / "deep"
    folder.mkdir(parents=True)
    names = [f"{kind}{i}" for kind in ("replaced", "written") for i in range(ROUNDS)]
    for name in names:
        (folder / name).write_text("old")
    box = container(work / "a", " ".join(f"/w/deep/{name}:Dcw" for name in names), "sleep 600")
    subprocess.run([COBLE, "shell", "sh", "-c", "echo 2 >/proc/sys/vm/drop_caches"], check=True)
    for name in names:
        file = folder / name if name.startswith("written") else work / "new"
        file.write_text("new")
        file.rename(folder / name)
        time.sleep(0.005)
    time.sleep(1)
    seen = {tuple(line.split("\t")[:2]) for line in docker("exec", box, "cat", "/tmp/events").splitlines()}
    docker("rm", "-f", box)
    missing = [name for name in names if ("D" if name.startswith("r") else "w", f"/w/deep/{name}") not in seen]
    print(f"{len(names)} files watched one by one, after a rest: {len(missing)} without an event")
    return missing


try:
    missing = others_come_and_go() + another_program_looks_first() + many_new_files() + after_a_rest()
    print("missing:", *missing[:12]) if missing else None
    sys.exit(bool(missing))
finally:
    shutil.rmtree(work)
