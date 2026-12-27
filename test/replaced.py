#!/usr/bin/env python3
"""A mount shows what is at its path on the Mac now, also after the file was replaced or the folder deleted and made
again. DOCKER_HOST=unix://... test/replaced.py [rounds]"""
import pathlib, shutil, subprocess, sys, tempfile, time

ROUNDS = int(sys.argv[1]) if len(sys.argv) > 1 else 40
IMAGE = "alpine:3.25"
work = pathlib.Path(tempfile.mkdtemp(prefix=".coble-test.", dir=pathlib.Path.home()))
boxes, failed = [], []


def docker(*args):
    r = subprocess.run(["docker", *args], capture_output=True, text=True)
    return " ".join((r.stdout + r.stderr).split())


def check(what, want, got):
    print("ok  " if got == want else "FAIL", what, "" if got == want else f"- want {want!r:.80}, got {got!r:.200}")
    if got != want:
        failed.append(what)


def container(*mounts, run="sleep 600", options=()):
    box = docker("run", "-d", "--rm", "--init", *options, *(f"-v{m}" for m in mounts), IMAGE, "sh", "-c", run)
    boxes.append(box)
    time.sleep(0.7)
    return box


def sh(box, command):
    return docker("exec", box, "sh", "-c", command)


def reader(box, file):
    """A program that has the file open, has read the first letters, and reads on when told."""
    run = f"cat {file} >/dev/null; exec 3<{file}; dd bs=3 count=1 <&3 2>/dev/null; read x; cat <&3"
    p = subprocess.Popen(["docker", "exec", "-i", box, "sh", "-c", run], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    p.stdout.read(3)
    return p


def replace(file, text):
    new = file.with_name("new")
    new.write_text(text)
    new.rename(file)


def files():
    d = work / "files"
    (d / "secret").mkdir(parents=True)
    (d / "secret/key").write_text("secret")
    names = ["over", "open", "vim", "again", "link", "kind", "inside", "seen", "busy"]
    for name in names:
        (d / name).write_text("old")
    box = container(*(f"{d}/{name}:/c/{name}" for name in names), run="""
        inotifyd - /c/seen:cwMDx >/tmp/seen &
        while :; do cat /c/busy >/dev/null 2>>/tmp/busy || echo failed >>/tmp/busy; done & sleep 600""")
    other = container(f"{d}:/d", run="""
        while :; do cat /d/busy >/dev/null 2>>/tmp/busy || echo failed >>/tmp/busy; done & sleep 600""")

    replace(d / "over", "new")
    check("replaced", "new", sh(box, "cat /c/over"))
    check("its date and size", "3", sh(box, "stat -c %s /c/over"))
    for i in range(3):
        replace(d / "over", f"new{i}")
        check(f"replaced again, {i}", f"new{i}", sh(box, "cat /c/over"))
    sh(box, "echo written >/c/over")
    check("written from inside", "written", (d / "over").read_text().strip())

    for place in (box, "/c/open"), (other, "/d/open"):
        for wait in 0, 1.5:  # Linux opens a file that it has in its memory only later
            (d / "open").write_text("old" + "x" * 20000)
            p = reader(*place)
            time.sleep(wait)
            replace(d / "open", "new")
            time.sleep(0.1)
            check(f"{place[1]}, replaced {wait} s after it was opened: the rest of the old one", "x" * 20000, p.communicate("\n")[0])

    (d / "vim").rename(d / "vim~")
    (d / "vim").write_text("new")
    check("moved away and written anew", "new", sh(box, "cat /c/vim"))

    (d / "again").unlink()
    sh(box, "cat /c/again")
    time.sleep(0.3)
    (d / "again").write_text("new")
    check("deleted, and made again later", "new", sh(box, "cat /c/again"))

    (d / "link").unlink()
    (d / "link").symlink_to("secret/key")
    got = sh(box, "cat /c/link")
    check("a symlink in its place leads nowhere", False, "secret" in got)

    (d / "kind").unlink()
    (d / "kind").mkdir()
    check("a folder in its place is not mounted", "regular file", sh(box, "stat -c %F /c/kind 2>/dev/null || echo regular file"))

    sh(other, "echo new >/d/n && mv /d/n /d/inside")
    time.sleep(1.1)  # Linux trusts a name for a second
    check("replaced by another container", "new", sh(box, "cat /c/inside"))

    for i in range(ROUNDS * 250):
        replace(d / "busy", f"new{i}")
    check(f"replaced {ROUNDS * 250} times and read all the time", "", sh(box, "cat /tmp/busy"))
    check("the same in a mounted folder", "", sh(other, "cat /tmp/busy"))

    steps = [lambda: (d / "seen").write_text("one"), lambda: replace(d / "seen", "two"),
             lambda: (d / "seen").write_text("three"), lambda: replace(d / "seen", "four")]
    for n, step in enumerate(steps, 1):
        before = len(sh(box, "cat /tmp/seen"))
        step()
        time.sleep(0.5)
        check(f"whoever watches it is told, {n}", True, "c" in sh(box, "cat /tmp/seen")[before:])


def folders():
    names = ["build", "watched", "inside", "moved", "trash"]
    for name in names:
        (work / name / "sub").mkdir(parents=True)
        (work / name / "page").write_text("old")
    box = container(*(f"{work}/{name}:/f/{name}" for name in names), options=["-w", "/f/inside"], run="""
        inotifyd - /f/watched:ncwMDx >/tmp/watched &
        while :; do cat page 2>/dev/null >/tmp/page.new; mv /tmp/page.new /tmp/page; sleep 0.05; done""")

    def again(name, files=("page",)):
        shutil.rmtree(work / name)
        (work / name).mkdir()
        for file in files:
            (work / name / file).write_text("new")

    again("build")
    check("made again", "page new", sh(box, "cd /f/build; ls; cat page"))
    sh(box, "echo x >/f/build/own")
    check("written from inside", ["own", "page"], sorted(p.name for p in (work / "build").iterdir()))
    for i in range(ROUNDS):
        again("build", ["page", f"n{i}"])
        got = sh(box, "ls /f/build")
        if got != f"n{i} page":
            check(f"made again, {i}", f"n{i} page", got)
            break
    else:
        check(f"made again {ROUNDS} times", True, True)

    again("inside")
    time.sleep(0.5)
    check("for a program that is in there", "new", sh(box, "cat /tmp/page"))

    again("watched", ["page", "first"])
    time.sleep(0.5)
    (work / "watched/later").write_text("x")
    (work / "watched/page").write_text("newer")
    time.sleep(0.5)
    seen = sh(box, "cat /tmp/watched")
    for name in "first", "later", "page":
        check(f"whoever watches it is told of {name}", True, name in seen)

    # Finder and editors delete this way
    trashed = pathlib.Path.home() / ".Trash" / f"{work.name}.trash"
    (work / "trash").rename(trashed)
    sh(box, "ls /f/trash")
    (work / "trash").mkdir()
    (work / "trash/page").write_text("new")
    check("moved to the trash, and made again", "page new", sh(box, "cd /f/trash; ls; cat page"))
    shutil.rmtree(trashed)

    (work / "moved").rename(work / "moved.old")
    (work / "moved").mkdir()
    time.sleep(0.3)
    sh(box, "echo x >/f/moved/own")
    check("only moved away: goes on with that one", True, (work / "moved.old/own").exists())


def several():
    """Reports of folders that are made again at the same time overtake each other."""
    dirs = [work / f"several{i}" for i in range(8)]
    for d in dirs:
        d.mkdir()
    box = container(*(f"{d}:/s/{i}" for i, d in enumerate(dirs)), run="""
        for i in 0 1 2 3 4 5 6 7; do inotifyd - /s/$i:n >/tmp/$i & done; sleep 600""")
    for _ in range(50):  # until all of them watch
        if sh(box, "cat /proc/[0-9]*/fdinfo/3 2>/dev/null | grep -c ^inotify") == "8":
            break
        time.sleep(0.1)
    else:
        check("8 programs watch", True, False)
    for n in range(8):
        for d in dirs:
            shutil.rmtree(d)
            d.mkdir()
            (d / f"n{n}").write_text("x")
        time.sleep(0.4)
    time.sleep(0.5)
    told = [sh(box, f"cut -f3 /tmp/{i}") for i in range(8)]
    check("8 watched folders made again 8 times", [" ".join(f"n{n}" for n in range(8))] * 8, told)


try:
    files()
    folders()
    several()
    print("failed:", *failed, sep="\n  ") if failed else print("all right")
    sys.exit(bool(failed))
finally:
    docker("rm", "-f", *boxes)
    shutil.rmtree(work)
