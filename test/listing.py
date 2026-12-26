#!/usr/bin/env python3
"""Changes files that a listing in progress has yet to return: what the listing knew about them must
not replace what is true now. Needs a running engine:
  DOCKER_HOST=unix://$HOME/.coble/docker.sock test/listing.py"""
import os, shutil, subprocess, sys, tempfile


def rounds():
    wrong = 0
    for r in range(20):
        d = f"/w/{r}"
        listing = os.scandir(d)
        seen = {next(listing).name for _ in range(5)}
        rest = sorted(os.listdir(d) if r % 2 else (f"{i:04}" for i in range(1500)))
        rest = [n for n in rest if n not in seen][:: 1500 // 120]
        want = {}
        for i, n in enumerate(rest):
            p = f"{d}/{n}"
            match i % 6:
                case 0:
                    with open(p, "a") as f:
                        f.write("+new")
                    want[n] = "old+new"
                case 1:
                    os.unlink(p)
                    want[n] = None
                case 2:
                    os.unlink(p)
                    with open(p, "w") as f:
                        f.write("again!")
                    want[n] = "again!"
                case 3:
                    os.truncate(p, 1)
                    want[n] = "o"
                case 4:
                    os.rename(p, p + ".moved")
                    want[n], want[n + ".moved"] = None, "old"
                case 5:
                    with open(p + ".tmp", "w") as f:
                        f.write("replaced")
                    os.rename(p + ".tmp", p)
                    want[n] = "replaced"
        for _ in listing:
            pass
        for n, text in want.items():
            p = f"{d}/{n}"
            try:
                size = os.stat(p).st_size
            except FileNotFoundError:
                size = None
            if size != (None if text is None else len(text)):
                wrong += 1
                if wrong < 6:
                    print(f"round {r}: {n} has {size} bytes, should have {text and len(text)}")
            if text is not None:
                with open(p, "a") as f:
                    f.write("!")
                with open(p) as f:
                    got = f.read()
                if got != text + "!":
                    wrong += 1
                    if wrong < 6:
                        print(f"round {r}: {n} is {got!r}, should be {text + '!'!r}")
        shutil.rmtree(d)
    print(f"{wrong} wrong" if wrong else "listings while files change: right")
    return wrong != 0


if sys.argv[1:] == ["--inside"]:
    sys.exit(rounds())
root = tempfile.mkdtemp(prefix=".coble-test.", dir=os.path.expanduser("~"))
try:
    for r in range(20):  # by the Mac, for the container to learn about them from the listing
        os.mkdir(f"{root}/{r}")
        for i in range(1500):
            with open(f"{root}/{r}/{i:04}", "w") as f:
                f.write("old")
    sys.exit(subprocess.run(
        ["docker", "run", "--rm", "-v", f"{root}:/w", "-v", f"{os.path.abspath(__file__)}:/t.py:ro",
         "python:3.13-alpine", "python3", "/t.py", "--inside"]).returncode)
finally:
    shutil.rmtree(root)
