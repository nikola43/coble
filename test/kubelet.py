#!/usr/bin/env python3
"""The kubelet's own Docker socket repeats answers (crates/agent/src/kubelet.rs). After every order, whoever gave it, the
next answer has to be right. Needs DOCKER_HOST=unix://<COBLE_HOME>/docker.sock, or Coble as Docker's current context."""
import http.client, json, socket, subprocess, sys

if "inside" not in sys.argv:
    sys.exit(subprocess.run(["docker", "run", "--rm", "-i", "-v", "/run:/run", "python:3.13-alpine", "python3", "-", "inside"],
                            stdin=open(__file__)).returncode)

DOCKER, KUBELET = "/run/docker.sock", "/run/kubelet-docker.sock"
IMAGE, LIST = "python:3.13-alpine", "/containers/json?all=1"


def ask(path, target, method="GET", body=None):
    connection = http.client.HTTPConnection("docker")
    connection.sock = socket.socket(socket.AF_UNIX)
    connection.sock.connect(path)
    connection.request(method, target, body and json.dumps(body), {"Content-Type": "application/json"})
    answer = connection.getresponse()
    data = answer.read()
    assert answer.status < 400, (method, target, data)
    return json.loads(data) if data else None


def names(): return {n for c in ask(KUBELET, LIST) for n in c["Names"]}
def tags(): return {t for i in ask(KUBELET, "/images/json") for t in i["RepoTags"] or []}


wrong = 0
for orders in (DOCKER, KUBELET):
    for i in range(20):
        name, tag = f"/kept-{i}", f"kept:{i}"
        names(), tags()  # so that there is something to repeat
        ask(orders, f"/images/{IMAGE}/tag?repo=kept&tag={i}", "POST")
        wrong += tag not in tags()
        ask(orders, f"/images/{tag}", "DELETE")
        wrong += tag in tags()
        new = ask(orders, f"/containers/create?name={name[1:]}", "POST", {"Image": IMAGE, "Cmd": ["sleep", "30"]})["Id"]
        wrong += name not in names()
        ask(orders, f"/containers/{new}/start", "POST")
        wrong += next(c["State"] for c in ask(KUBELET, LIST) if c["Id"] == new) != "running"
        ask(orders, f"/containers/{new}?force=1", "DELETE")
        wrong += name in names()
print("answers for the kubelet after 200 orders:", f"{wrong} WRONG" if wrong else "right")
sys.exit(wrong > 0)
