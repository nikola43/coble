#!/usr/bin/env python3
"""Edits of the same files from the Mac and from a container, one side at a time: whoever opens a
file next has to see exactly what was written last. First files that change their names right before
the container uses them, then programs that start right after a change, then random edits, half of
them while a program watches the folder, which makes Linux ask the Mac on its own as well. Needs a
running engine:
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
    elif op == "fchmod":
        with open(path) as f:
            os.fchmod(f.fileno(), arg)
    elif op == "utime":
        os.utime(path, (arg, arg))
    elif op == "link":
        os.link(path, os.path.join(root, arg))
    return "ok"


if sys.argv[1:] == ["--serve"]:
    for line in sys.stdin:
        print(json.dumps(act("/w", *json.loads(line))), flush=True)
    sys.exit()

seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 30
seed = int(sys.argv[2]) if len(sys.argv) > 2 else random.randrange(1 << 30)
rnd = random.Random(seed)
root = tempfile.mkdtemp(prefix=".coble-test.", dir=os.path.expanduser("~"))
box_name = f"coble-test-{os.getpid()}"
box = subprocess.Popen(
    ["docker", "run", "--rm", "-i", "--name", box_name, "-v", f"{root}:/w", "-v", f"{os.path.abspath(__file__)}:/t.py:ro",
     "python:3.13-alpine", "python3", "/t.py", "--serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)


def guest(*args):
    box.stdin.write(json.dumps(args) + "\n")
    box.stdin.flush()
    line = box.stdout.readline()
    if not line:  # 135: it read from a mapped file where Linux knew a wrong length
        print(f"seed {seed}, step {steps}: the container ended with {box.wait()} at {args}", *history[-12:], sep="\n")
        sys.exit(1)
    return json.loads(line)


sides = {"mac": lambda *a: act(root, *a), "box": guest}
want, modes, history, steps = {}, {}, [], 0
names = [f"f{i}" for i in range(6)]


def renamed(op, arg, mode):
    """The Mac gives the name `a` to another file, and the container does `op` to `a` before macOS
    has reported that. The first file must stay as it is."""
    act(root, "write", "a", "old")
    act(root, "chmod", "a", mode)
    guest("read", "a", None)
    act(root, "move", "a", "b")
    act(root, "write", "a", "new")
    ctime = lambda: [os.stat(os.path.join(root, n)).st_ctime_ns for n in "ab"]
    a, b = ctime()
    guest(op, "a", arg)
    a, b = a != ctime()[0], b != ctime()[1]
    got, text = guest("read", "a", None), act(root, "read", "a", None)
    if b or a != (op != "read") or got != text:
        print(f"{op} {arg}: {'the wrong' if b else 'no' if not a else 'the right'} file changed, then read {got!r}, should be {text!r}")
        sys.exit(1)
    for n in os.listdir(root):
        os.unlink(os.path.join(root, n))


def started(i):
    """The Mac swaps a folder and appends to a file, after so many other changes that macOS reports
    late. A program that starts then sees both, though the container knew the old ones."""
    path = lambda *names: os.path.join(root, f"s{i}", *names)
    for folder, text in ("dir", "old"), ("next", "new"):
        os.makedirs(path(folder))
        act(path(folder), "write", "f", text)
    act(path(), "write", "grows", "1")
    guest("read", f"s{i}/dir/f", None)
    guest("read", f"s{i}/grows", None)
    os.mkdir(path("many"))
    for n in range(500):
        act(path("many"), "write", str(n), "x")
    os.rename(path("dir"), path("last"))
    os.rename(path("next"), path("dir"))
    act(path(), "append", "grows", "2")
    os.unlink(path("many", "0"))
    look = f"cd /w/s{i} && cat dir/f && stat -c ' %s' grows && echo * && ls many | wc -l"
    got = subprocess.run(["docker", "exec", box_name, "sh", "-c", look], capture_output=True, text=True).stdout
    shutil.rmtree(path())
    right = "new 2\ndir grows last many\n499\n"
    if got != right:
        print(f"a program that starts after a change sees {got!r}, should be {right!r} (round {i})")
        sys.exit(1)


try:
    for case in [("read", None, 0o644), ("append", "+", 0o644), ("truncate", 1, 0o644), ("chmod", 0o600, 0o644),
                 ("chmod", 0o600, 0o600), ("fchmod", 0o600, 0o600), ("utime", 10**9, 0o644), ("link", "c", 0o644)] * 20:
        renamed(*case)
    for i in range(20):
        started(i)
    end, watcher = time.time() + seconds, ["docker", "exec", "-d", box_name, "inotifyd", "-", "/w"]
    while time.time() < end:
        steps += 1
        if watcher and time.time() > end - seconds / 2:
            subprocess.run(watcher, check=True)
            watcher = None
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
        mode = modes.pop(name, None) if op in ("replace", "delete", "move") else modes.get(name)
        if op in ("chmod", "move"):
            modes[name if op == "chmod" else arg] = arg if op == "chmod" else mode
        for n, mode in modes.items():
            if mode and os.stat(os.path.join(root, n)).st_mode & 0o777 != mode:
                print(f"seed {seed}, step {steps}: {n} should have mode {mode:o}", *history[-12:], sep="\n")
                sys.exit(1)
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
