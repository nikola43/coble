#!/usr/bin/env python3
"""Random edits of the same files from the Mac and from a container, one side at a time: whoever
opens a file next has to see exactly what was written last. Needs a running engine:
  DOCKER_HOST=unix://$HOME/.coble/docker.sock test/bothsides.py [seconds] [seed]
Runs itself as the other side in the container."""
import json, mmap, os, random, shutil, subprocess, sys, tempfile, time


def act(root, op, name, arg):
    path = os.path.join(root, name)
    if op == "read":
        try:
            with open(path, "rb") as f:
                return f.read().decode()
        except FileNotFoundError:
            return None
    if op == "mapped":
        try:
            with open(path, "rb") as f:
                size = os.fstat(f.fileno()).st_size
                return mmap.mmap(f.fileno(), size, prot=mmap.PROT_READ)[:].decode() if size else ""
        except FileNotFoundError:
            return None
    if op == "write":
        with open(path, "w") as f:
            f.write(arg)
    elif op == "append":
        with open(path, "a") as f:
            f.write(arg)
    elif op == "patch":  # same size, and the old date put back
        st = os.stat(path)
        with open(path, "r+") as f:
            f.write(arg)
        os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns))
    elif op == "replace":
        with open(path + ".tmp", "w") as f:
            f.write(arg)
        os.rename(path + ".tmp", path)
    elif op == "truncate":
        os.truncate(path, arg)
    elif op == "delete":
        os.unlink(path)
    elif op == "move":
        os.rename(path, os.path.join(root, arg))
    elif op == "chmod":
        os.chmod(path, arg)
    return "ok"


if sys.argv[1:] == ["--serve"]:
    for line in sys.stdin:
        print(json.dumps(act("/w", *json.loads(line))), flush=True)
    sys.exit()

seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 30
seed = int(sys.argv[2]) if len(sys.argv) > 2 else random.randrange(1 << 30)
rnd = random.Random(seed)
root = tempfile.mkdtemp(prefix=".coble-test.", dir=os.path.expanduser("~"))
box = subprocess.Popen(
    ["docker", "run", "--rm", "-i", "-v", f"{root}:/w", "-v", f"{os.path.abspath(__file__)}:/t.py:ro",
     "python:3.13-alpine", "python3", "/t.py", "--serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)


def guest(*args):
    box.stdin.write(json.dumps(args) + "\n")
    box.stdin.flush()
    return json.loads(box.stdout.readline())


sides = {"mac": lambda *a: act(root, *a), "box": guest}
want, history, steps = {}, [], 0
names = [f"f{i}" for i in range(6)]
try:
    end = time.time() + seconds
    while time.time() < end:
        steps += 1
        name, side = rnd.choice(names), rnd.choice(["mac", "box"])
        have = want.get(name)
        text = "".join(rnd.choices("abcdefgh\n", k=rnd.choice([0, 1, 10, 1000, 4095, 4096, 4097, 20000])))
        ops = ["write", "replace"] + (["append", "patch", "truncate", "delete", "move", "chmod"] if have is not None else [])
        op, arg = rnd.choice(ops), text
        if op == "append":
            want[name] = have + text
        elif op == "patch":
            arg = text[: len(have)]
            want[name] = arg + have[len(arg):]
        elif op == "truncate":
            arg = rnd.randrange(len(have) + 1)
            want[name] = have[:arg]
        elif op == "delete":
            want[name] = None
        elif op == "move":
            arg = rnd.choice([n for n in names if n != name])
            want[arg], want[name] = have, None
        elif op == "chmod":
            arg = rnd.choice([0o644, 0o600, 0o755])
        else:
            want[name] = text
        history.append((side, op, name, arg if len(str(arg)) < 20 else f"{len(arg)} bytes"))
        sides[side](op, name, arg)
        for _ in range(rnd.choice([1, 1, 2])):
            reader, how = rnd.choice(["mac", "box", "box"]), rnd.choice(["read", "read", "mapped"])
            for n in {name, arg if op == "move" else name, rnd.choice(names)}:
                got = sides[reader](how, n, None)
                history.append((reader, how, n))
                if got != want.get(n):
                    size = lambda v: "no file" if v is None else f"{len(v)} bytes"
                    print(f"seed {seed}, step {steps}: {reader} {how} {n}: {size(got)}, should be {size(want.get(n))}")
                    print(*[h for h in history if n in map(str, h)][-12:], sep="\n")
                    sys.exit(1)
    print(f"{steps} changes, every read right (seed {seed})")
finally:
    box.stdin.close()
    box.wait()
    shutil.rmtree(root)
