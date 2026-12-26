#!/usr/bin/env python3
"""Published ports as the Mac sees them. Needs DOCKER_HOST."""
import hashlib, os, random, socket, subprocess, sys, threading, time

NAME, PORT, failed = "coble-test-ports", random.randint(20000, 29000), False
SERVER = """
import socket, threading
t = socket.create_server(("", 80)); u = socket.socket(type=socket.SOCK_DGRAM); u.bind(("", 80))
def udp():
    while True:
        data, who = u.recvfrom(65535)
        for n in range(3 if data == b"three" else 1): u.sendto(data, who)
def tcp(c):
    while data := c.recv(65536): c.sendall(data)
    c.sendall(b"bye"); c.close()
threading.Thread(target=udp, daemon=True).start()
while True: threading.Thread(target=tcp, args=(t.accept()[0],), daemon=True).start()
"""

def ok(what, right):
    global failed
    failed |= not right
    print(("ok    " if right else "WRONG ") + what)

def docker(*args):
    return subprocess.run(("docker", *args), capture_output=True, text=True)

def start():
    ports = [f"--publish=127.0.0.1:{PORT}:80", f"--publish=127.0.0.1:{PORT}:80/udp"]
    r = docker("run", "-d", "--rm", "--name", NAME, *ports, "python:3.13-alpine", "python", "-c", SERVER)
    assert r.returncode == 0, r.stderr
    for _ in range(200):
        if echo(b"x") == b"xbye": return
        time.sleep(0.05)

def echo(data):
    try:
        s = socket.create_connection(("localhost", PORT), 5)
        def send(): s.sendall(data); s.shutdown(socket.SHUT_WR)
        t = threading.Thread(target=send); t.start()
        got = bytearray()
        while part := s.recv(1 << 20): got += part
        t.join()
        return bytes(got)
    except OSError: return None

def client(ip="127.0.0.1"):
    s = socket.socket(socket.AF_INET6 if ":" in ip else socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 1 << 17); s.settimeout(3); s.connect((ip, PORT))
    return s

def ask(s, data):
    try: s.send(data); return s.recv(65535)
    except OSError: return None

docker("rm", "-f", NAME)
try:
    start()
    big = os.urandom(64 << 20)
    ok("tcp: 64 MB there and back, with an end in each direction", echo(big) == big + b"bye")
    ok("udp", ask(client(), b"hello") == b"hello")
    ok("udp over IPv6", ask(client("::1"), b"six") == b"six")
    for size in (0, 1, 1500, 9000, 65000 if sys.platform != "darwin" else 60000):
        ok(f"udp: a packet of {size} bytes", ask(client(), big[:size]) == big[:size])
    s = client()
    ok("udp: three answers to one packet", [ask(s, b"three"), s.recv(99), s.recv(99)] == [b"three"] * 3)
    wrong = []
    def talk(n):
        s = client()
        for i in range(500):
            if ask(s, b"%d %d" % (n, i)) != b"%d %d" % (n, i): return wrong.append((n, i))
    talkers = [threading.Thread(target=talk, args=(n,)) for n in range(20)]
    for t in talkers: t.start()
    for t in talkers: t.join()
    ok("udp: 20 clients at once get their own answers", not wrong)
    docker("rm", "-f", NAME); time.sleep(0.5)
    ok("a removed container leaves no port behind", echo(b"x") is None and ask(client(), b"x") is None)
    start()
    ok("the next container on that port gets both", echo(b"y") == b"ybye" and ask(client(), b"y") == b"y")
finally:
    docker("rm", "-f", NAME)
sys.exit(failed)
