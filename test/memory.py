#!/usr/bin/env python3
"""Programs fill memory, check it and free it, while Linux gives free blocks back to the Mac. Fresh
memory has to be zero, and memory in use has to keep its contents. Then one program takes 1.5 GB, and
the Mac has to get them back. Needs a running engine with nothing else in it:
  DOCKER_HOST=unix://$HOME/.coble/docker.sock test/memory.py [seconds]
Runs itself in the container."""
import mmap, os, random, re, subprocess, sys, time


def work(seconds):
    rnd, end = random.Random(), time.monotonic() + seconds
    while time.monotonic() < end:
        size = rnd.choice([1, 16, 128, 512, 2048, 4096]) * rnd.randint(1, 4) * 4096
        # One page longer than 2 MB, so that no two blocks of the Mac's or of Linux's are alike.
        block = rnd.randbytes((2 << 20) + 4096)
        want = (block * (size // len(block) + 1))[:size]
        with mmap.mmap(-1, size) as memory:
            if memory[:] != bytes(size):
                sys.exit(f"fresh memory is not zero ({size} bytes)")
            memory[:] = want
            time.sleep(rnd.choice([0, 0, 1, 3]))
            if memory[:] != want:
                sys.exit(f"memory has changed ({size} bytes)")
        time.sleep(rnd.choice([0, 0, 0, 2.5]))  # Linux reports free blocks every 2 seconds


if sys.argv[1:2] == ["--work"]:
    for _ in range(8):
        if os.fork() == 0:
            work(float(sys.argv[2]))
            os._exit(0)
    if failed := [status for _ in range(8) if (status := os.wait()[1])]:
        sys.exit(f"processes ended with status {failed}")
    with mmap.mmap(-1, 1536 << 20) as memory:
        for _ in range(1536):
            memory.write(b"x" * (1 << 20))
        time.sleep(4)
    sys.exit()

seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 30
engine = subprocess.check_output(["lsof", "-t", os.environ["DOCKER_HOST"].removeprefix("unix://")], text=True).split()[0]


def used():
    top = subprocess.check_output(["/usr/bin/top", "-l", "1", "-pid", engine, "-stats", "mem"], text=True)
    size, unit = re.match(r"(\d+)([MG])", top.splitlines()[-1]).groups()
    return int(size) * (1024 if unit == "G" else 1)


box = subprocess.Popen(["docker", "run", "--rm", "-v", f"{os.path.abspath(__file__)}:/t.py:ro",
                        "python:3.13-alpine", "python3", "/t.py", "--work", str(seconds)])
before, most = used(), 0
while box.poll() is None:
    most = max(most, used())
if box.returncode:
    sys.exit("WRONG: see above")
for waited in range(1, 41):
    time.sleep(1)
    if (rest := used()) < most - 1200:
        break
else:
    sys.exit(f"WRONG: the Mac does not get its memory back ({before} MB before, {most} in use, {rest} after)")
print(f"every byte right; {before} MB before, {most} in use, {rest} within {waited} s after")
