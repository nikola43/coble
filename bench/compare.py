#!/usr/bin/env python3
"""Coble against OrbStack, or any other engine: the tests of
https://computingforgeeks.com/docker-desktop-vs-orbstack-vs-colima/ and a few more.

  bench/compare.py                          every test but the two slow ones, 5 rounds, ~8 minutes
  bench/compare.py run compose              only these tests
  bench/compare.py --rounds 3 memory        120 s of rest with one nginx, then memory and CPU
  bench/compare.py --cold coble cold        stops and starts that engine: its containers stop too
  bench/compare.py --engine NAME=SOCKET ... instead of the two default engines

The engines take turns within each round, and the order changes, so that whatever else the Mac does
hits all of them. Medians. Images are named by digest, so your own tags stay as they are.
"""

import argparse, json, os, pathlib, re, statistics, subprocess, sys, tempfile, time

HERE = pathlib.Path(__file__).resolve().parent
COBLE = HERE.parent / "target/release/coble"
HOME = pathlib.Path(os.environ.get("COBLE_HOME", pathlib.Path.home() / ".coble"))
ALPINE = "alpine@sha256:deacde40308b959536d03736c06b3d40e090189155a25fe244ec5c606cf9dc2e"
NGINX = "nginx@sha256:a3554c0d0b48177b1413c26e01f695334428020d9df01243fbae3e11cfd17417"
REDIS = "redis@sha256:7c001f908c1ff6b7cb87fabf75dce17abea4de0f4a4a1e26d94a43a7c2a4ddb2"
POSTGRES = "postgres@sha256:266d3c257594e195b309ae9d1805e54c788f1d7b375f56bf6c367aac6c917e7b"
PYTHON = "python@sha256:2dafa4c95926379dcc636436837cce19e084c7c42cf65f141e011529febca06e"
NODE = "node@sha256:b68355f52e69a1401b0dfa53f8655f4fe906cf92729e6a5a4b25966de109c975"  # for amd64 only
AMD64 = "--platform", "linux/amd64"

MOUNT = HERE.parent / "out/bench.noindex"  # Spotlight would index it between the tests

COMPOSE = f"""
services:
  web:
    image: {NGINX}
    ports: ["127.0.0.1::80"]
    depends_on: {{db: {{condition: service_healthy}}}}
  cache:
    image: {REDIS}
    healthcheck: {{test: [CMD, redis-cli, ping], interval: 100ms, retries: 300}}
  db:
    image: {POSTGRES}
    environment: {{POSTGRES_PASSWORD: example}}
    volumes: ["db:/var/lib/postgresql/data"]
    healthcheck: {{test: [CMD-SHELL, pg_isready -U postgres], interval: 100ms, retries: 600}}
volumes: {{db: {{}}}}
"""
LOOP = "import time; t = time.time(); s = 0\nfor i in range(10_000_000): s += i\nprint(time.time() - t)"

results = {}  # test -> engine -> values


def note(test, engine, value):
    results.setdefault(test, {}).setdefault(engine, []).append(value)


def docker(engine, *args, **options):
    options = {"check": True, "capture_output": True, "text": True, **options}
    return subprocess.run(["docker", "-H", f"unix://{ENGINES[engine]}", *args], **options).stdout


def timed(test, engine, *args, **options):
    start = time.monotonic()
    docker(engine, *args, **options)
    note(test, engine, (time.monotonic() - start) * 1000)


def warm(engine):
    docker(engine, "run", "--rm", ALPINE, "true")  # the first command after the other engine's turn finds cold caches
    timed("run --rm alpine true, ms", engine, "run", "--rm", ALPINE, "true")
    timed("the same with a published port, ms", engine, "run", "--rm", "-p", "127.0.0.1::80", ALPINE, "true")
    docker(engine, "run", "-d", "--name", "coble-bench", ALPINE, "sleep", "600")
    timed("exec true, ms", engine, "exec", "coble-bench", "true")
    timed("rm -f a running container, ms", engine, "rm", "-f", "coble-bench")


def compose(engine, test="", interval="100ms"):  # often, so that the time shows the start and not the wait for a check
    with tempfile.TemporaryDirectory() as folder:
        pathlib.Path(folder, "compose.yaml").write_text(COMPOSE.replace("100ms", interval))
        project = ("compose", "--project-directory", folder, "-p", "coble-bench")
        timed(f"{test}compose up --wait: web, cache, database, ms", engine, *project, "up", "-d", "--wait")
        timed(f"{test}compose down -v, ms", engine, *project, "down", "-v")


def files(engine):
    for where, volume in ("a folder of the Mac", f"{MOUNT}:/bench"), ("a volume", "/bench"):
        out = docker(engine, "run", "--rm", "-v", f"{HERE}/files.sh:/files.sh:ro", "-v", volume, ALPINE,
                     "sh", "/files.sh", "/bench")
        for line in out.splitlines():
            test, ms = line.split()
            note(f"{where}: {test}, ms", engine, float(ms))


def article(engine):
    """Files, Compose and a database's first start in the article's own form: health checks once a second."""
    out = docker(engine, "run", "--rm", "-v", f"{HERE}/files.sh:/files.sh:ro", "-v", f"{MOUNT}:/bench", ALPINE,
                 "sh", "/files.sh", "/bench", "article")
    for line in out.splitlines():
        test, ms = line.split()
        note(f"article: {test}, ms", engine, float(ms))
    compose(engine, "article: ", "1s")
    start = time.monotonic()
    docker(engine, "run", "-d", "--name", "coble-bench", "-e", "POSTGRES_PASSWORD=example", "--health-retries", "60",
           "--health-cmd", "pg_isready -U postgres", "--health-interval", "1s", POSTGRES)
    try:
        while docker(engine, "inspect", "-f", "{{.State.Health.Status}}", "coble-bench").strip() != "healthy":
            time.sleep(0.02)
        note("article: PostgreSQL until healthy, ms", engine, (time.monotonic() - start) * 1000)
    finally:
        docker(engine, "rm", "-f", "-v", "coble-bench")


def python(engine):
    for arch in "arm64", "amd64":
        seconds = docker(engine, "run", "--rm", "--platform", f"linux/{arch}", PYTHON, "python", "-c", LOOP)
        note(f"Python loop, {arch}, ms", engine, float(seconds) * 1000)


def amd64(engine):
    timed("start Node for amd64, ms", engine, "run", "--rm", *AMD64, NODE, "node", "-e", "")
    many = "for i in $(seq 200); do /bin/true; done"
    timed("200 tiny programs for amd64, ms", engine, "run", "--rm", *AMD64, ALPINE, "sh", "-c", many)


def database(engine):
    """Client and server in one container: what counts is how fast Linux switches between them."""
    def ask(*command):
        return docker(engine, "exec", "coble-bench", *command)

    docker(engine, "run", "-d", "--name", "coble-bench", "-e", "POSTGRES_PASSWORD=example", POSTGRES)
    try:
        ready = "until pg_isready -q -h 127.0.0.1; do sleep 0.1; done; pgbench -q -i -s 10 -U postgres postgres"
        ask("sh", "-c", ready)
        for clients in 1, 16, 64:
            out = ask("pgbench", "-S", "-M", "prepared", "-T", "3", "-U", "postgres", "-h", "127.0.0.1",
                      "-c", str(clients), "-j", str(min(clients, 8)), "postgres")
            note(f"PostgreSQL, clients: {clients}, queries/s", engine, float(re.search(r"tps = ([\d.]+)", out)[1]))
    finally:
        docker(engine, "rm", "-f", "-v", "coble-bench")
    docker(engine, "run", "-d", "--name", "coble-bench", REDIS)
    try:
        ask("sh", "-c", "until redis-cli ping; do sleep 0.1; done")
        for clients in 1, 50:
            out = ask("redis-benchmark", "-t", "get", "-n", str(40_000 + 5_000 * clients), "-c", str(clients), "-q", "--csv")
            note(f"Redis, clients: {clients}, requests/s", engine, float(re.search(r'"GET","([\d.]+)', out)[1]))
    finally:
        docker(engine, "rm", "-f", "-v", "coble-bench")


def network(engine):
    """From a container's web server through a published port, on one connection."""
    script = "head -c 1073741824 /dev/zero > /usr/share/nginx/html/big; exec nginx -g 'daemon off;'"
    docker(engine, "run", "-d", "--name", "coble-bench", "-p", "127.0.0.1::80", NGINX, "sh", "-c", script)
    try:
        port = docker(engine, "port", "coble-bench", "80").strip().split(":")[-1]
        url = f"http://127.0.0.1:{port}"
        for _ in range(200):
            if subprocess.run(["curl", "-sf", "-o", "/dev/null", url]).returncode == 0:
                break
            time.sleep(0.05)
        speed = ["curl", "-s", "-o", "/dev/null", "-w"]
        docker(engine, "exec", "coble-bench", "sync")  # or the first download waits for the disk
        out = subprocess.run([*speed, "%{speed_download}\n", f"{url}/big?[1-5]"], capture_output=True, text=True)
        note("download from a container, GB/s", engine, statistics.median(map(float, out.stdout.split())) / 1e9)
        out = subprocess.run([*speed, "%{time_total}\n", f"{url}/50x.html?[1-300]"], capture_output=True, text=True)
        note("a small HTTP request, ms", engine, statistics.median(map(float, out.stdout.split())) * 1000)
    finally:
        docker(engine, "rm", "-f", "coble-bench")


def processes(engine):
    """Whoever listens on its Docker socket. Both engines are one process, with the VM in it."""
    return subprocess.run(["lsof", "-t", ENGINES[engine]], capture_output=True, text=True).stdout.split()


def usage(engine):
    """Memory in MB as Activity Monitor counts it, and seconds of CPU so far."""
    memory = cpu = 0
    units = {"K": 1 / 1024, "M": 1, "G": 1024, "B": 1 / 1024 / 1024}
    for pid in processes(engine):
        top = subprocess.run(["/usr/bin/top", "-l", "1", "-pid", pid, "-stats", "mem"], capture_output=True, text=True)
        size = re.match(r"(\d+)([BKMG])", top.stdout.splitlines()[-1])
        memory += int(size[1]) * units[size[2]]
        clock = subprocess.run(["ps", "-o", "time=", "-p", pid], capture_output=True, text=True).stdout.strip()
        cpu += sum(float(part) * 60**i for i, part in enumerate(reversed(clock.split(":"))))
    return memory, cpu


def memory(engine):
    docker(engine, "run", "-d", "--name", "coble-bench", NGINX)
    try:
        time.sleep(60)
        _, before = usage(engine)
        time.sleep(60)
        size, after = usage(engine)
    finally:
        docker(engine, "rm", "-f", "coble-bench")
    note("memory with one nginx after 120 s, MB", engine, size)
    note("CPU over the last minute of it, %", engine, (after - before) / 60 * 100)


def cold(engine):
    if engine not in args.cold:
        return print(f"cold: not for {engine}, because it would stop its containers (--cold {engine})")
    old = processes(engine)
    if engine == "coble":
        subprocess.run([COBLE, "down"], capture_output=True)
        command = [COBLE, "daemon"]
    else:
        subprocess.run(["orbctl", "stop"], check=True, capture_output=True)
        command = ["orbctl", "start"]
    while old and subprocess.run(["ps", "-p", ",".join(old)], capture_output=True).returncode == 0:
        time.sleep(0.1)
    time.sleep(3)
    begin = time.monotonic()
    subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    while subprocess.run(["docker", "-H", f"unix://{ENGINES[engine]}", "info"], capture_output=True).returncode:
        time.sleep(0.01)
    note("cold start until docker info answers, ms", engine, (time.monotonic() - begin) * 1000)
    docker(engine, "run", "--rm", ALPINE, "true")
    note("cold start until a first container has run, ms", engine, (time.monotonic() - begin) * 1000)


TESTS = {t.__name__: t for t in (warm, compose, files, article, python, amd64, database, network, memory, cold)}
parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
parser.add_argument("tests", nargs="*", help=" ".join(TESTS))
parser.add_argument("--rounds", type=int, default=5)
parser.add_argument("--engine", action="append", default=[], metavar="NAME=SOCKET")
parser.add_argument("--cold", action="append", default=[], metavar="NAME")
parser.add_argument("--json", metavar="FILE", help="write every single value there")
args = parser.parse_args()
ENGINES = dict(e.split("=", 1) for e in args.engine) or {
    "coble": str(HOME / "docker.sock"),
    "orbstack": str(pathlib.Path.home() / ".orbstack/run/docker.sock"),
}
chosen = args.tests or [t for t in TESTS if t not in ("memory", "cold")]
if unknown := set(chosen) - set(TESTS):
    parser.error(f"no such test: {' '.join(unknown)}")

MOUNT.mkdir(parents=True, exist_ok=True)
for engine in ENGINES:  # neither downloads nor leftovers count
    docker(engine, "rm", "-f", "coble-bench", check=False)
    for image in {ALPINE, NGINX, REDIS, POSTGRES, PYTHON}:
        if not docker(engine, "image", "ls", "-q", image):
            print(f"{engine} downloads {image.split('@')[0]}", file=sys.stderr)
            docker(engine, "pull", "-q", image)
    for image in ALPINE, NODE, PYTHON:
        docker(engine, "run", "--rm", *AMD64, image, "true")
load = []
for round in range(args.rounds):
    for test in chosen:
        for engine in list(ENGINES)[:: 1 if round % 2 else -1]:
            load.append(os.getloadavg()[0])
            TESTS[test](engine)
            print(f"round {round + 1}/{args.rounds}  {test}  {engine}", file=sys.stderr)

print(f"\nMedians of {args.rounds} rounds, load {min(load):.0f} to {max(load):.0f}.\n")
print(f"| | {' | '.join(ENGINES)} | |\n|---|{'---:|' * len(ENGINES)}---|")
for test, by_engine in results.items():
    medians = [statistics.median(by_engine[e]) if e in by_engine else None for e in ENGINES]
    cells = ["–" if m is None else f"{m:.2f}" if m < 10 else f"{m:,.0f}" for m in medians]
    verdict = ""
    if None not in medians and len(medians) == 2 and min(medians) > 0:
        ratio = medians[1] / medians[0]
        ratio = 1 / ratio if test.endswith("/s") else ratio
        verdict = f"{ratio:.1f}× better" if ratio > 1.05 else f"{1 / ratio:.1f}× worse" if ratio < 0.95 else "same"
    print(f"| {test} | {' | '.join(cells)} | {verdict} |")
if args.json:
    pathlib.Path(args.json).write_text(json.dumps(results, indent=1))
