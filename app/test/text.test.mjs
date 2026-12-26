// node --test app/test/text.test.mjs
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { flagOf } from "../ui/js/flag.js";
import * as t from "../ui/js/text.js";

test("states of containers", () => {
  for (const [docker, words] of [
    ["Up 2 hours", "Running for 2 hours"], ["Up Less than a second", "Running for less than a second"], ["Up About a minute (healthy)", "Running for about a minute, healthy"],
    ["Up 3 seconds (health: starting)", "Running for 3 seconds, health check starting"], ["Up 5 minutes (Paused)", "Paused, started 5 minutes ago"],
    ["Exited (0) 3 days ago", "Stopped 3 days ago"], ["Exited (137) About an hour ago", "Stopped about an hour ago with code 137"],
    ["Restarting (1) 4 seconds ago", "Keeps stopping and is started again"], ["Created", "Never started"], ["Dead", "Dead"],
  ]) assert.equal(t.state(docker), words);
});

test("search", () => {
  const best = (typed, names) => names.map((n) => [t.match(typed, ...[n].flat()), n]).filter(([s]) => s).sort((a, b) => b[0] - a[0]).map(([, n]) => [n].flat()[0]);
  assert.deepEqual(best("web", ["cobweb", "harbour-web-1", "web", "api"]), ["web", "harbour-web-1", "cobweb"]);
  assert.deepEqual(best("API log", [["api", "Logs"], ["api", "Terminal"], ["catalogue", "api"]]), ["api", "catalogue"]);
  assert.equal(t.match("", "anything"), 1);
  assert.equal(t.match("nginx zoo", "api", "nginx:alpine"), 0);
});

test("flags", () => {
  const same = (a, b) => assert.deepEqual(flagOf(a), flagOf(b));
  same("nginx:alpine", "docker.io/library/nginx@sha256:00");
  same("localhost:5000/team/app:1", "ghcr.io/team/app");
  const known = "nginx postgres redis valkey/valkey node python alpine debian ubuntu fedora mysql mariadb mongo rabbitmq grafana/grafana traefik caddy httpd golang rust php".split(" ");
  assert.equal(new Set(known.map((n) => JSON.stringify(flagOf(n)))).size, known.length);
});

test("ports", () => {
  assert.deepEqual(t.ports("8080:80, 127.0.0.1:53:53/udp\n443"), {
    exposed: { "80/tcp": {}, "53/udp": {}, "443/tcp": {} },
    bindings: {
      "80/tcp": [{ HostIp: "", HostPort: "8080" }],
      "53/udp": [{ HostIp: "127.0.0.1", HostPort: "53" }],
      "443/tcp": [{ HostIp: "", HostPort: "443" }],
    },
  });
  for (const bad of ["x", "0:80", "70000:80", "80:", "1:2:3", "80/icmp"]) assert.throws(() => t.ports(bad), bad);
});

test("mounts, variables and commands", () => {
  assert.deepEqual(t.mounts("data:/var/lib/x\n ~/src:/src:ro \n", "/Users/me"), ["data:/var/lib/x", "/Users/me/src:/src:ro"]);
  for (const bad of ["data", "data:rel", "a:/b:zz", ":/b", "a:/b:ro:x"]) assert.throws(() => t.mounts(bad, ""), bad);
  assert.deepEqual(t.env("A=1\nB=x=y z"), ["A=1", "B=x=y z"]);
  assert.throws(() => t.env("NOPE"));
  assert.deepEqual(t.words(`sh -c 'echo "hi there"' "" a\\ b "q\\"q"`), ["sh", "-c", 'echo "hi there"', "", "a b", 'q"q']);
  assert.throws(() => t.words("echo 'open"));
  assert.equal(t.quote("/a/b-c.d"), "/a/b-c.d");
  assert.deepEqual(t.words(`x ${t.quote("/it's a/$HOME")}`), ["x", "/it's a/$HOME"]);
});

test("image names", () => {
  assert.deepEqual(t.imageRef("nginx"), ["nginx", "latest"]);
  assert.deepEqual(t.imageRef("host:5000/a/b"), ["host:5000/a/b", "latest"]);
  assert.deepEqual(t.imageRef("host:5000/a/b:1.2"), ["host:5000/a/b", "1.2"]);
  assert.deepEqual(t.imageRef("a@sha256:ff"), ["a", "sha256:ff"]);
  for (const bad of ["", "a b", "a\nb"]) assert.throws(() => t.imageRef(bad));
});

test("log colours", () => {
  const style = {};
  assert.deepEqual(t.ansi("\x1b[1;32mok\x1b[0m done\x1b[31m", style), [{ text: "ok", look: "c2 bold" }, { text: " done", look: "" }]);
  assert.deepEqual(t.ansi("still red\x1b[39m\x1b[2K\x1b]0;title\x07 plain\x00", style), [{ text: "still red", look: "c1" }, { text: " plain", look: "" }]);
  assert.deepEqual(t.ansi("10%\r50%\r100%\r", {}), [{ text: "100%", look: "" }]);
  assert.deepEqual(t.ansi("\x1b[38;5;9ma\x1b[38;2;1;2;3mb\x1b[96mc", {}).map((r) => r.look), ["c9", "c14"]);
  assert.deepEqual(t.ansi("", {}), []);
});

test("sizes and times", () => {
  assert.match(t.bytes(62_800_000), /^62[.,]8 MB$/);
  assert.equal(t.bytes(999_600), "1 MB");
  assert.equal(t.bytes(0), "0 B");
  assert.equal(t.bytes(undefined), "–");
  const now = Date.parse("2026-12-23T12:00:00Z");
  const at = (s) => t.ago(now / 1000 - s, now);
  assert.deepEqual([5, 60, 3580, 7200, 86400 * 3, 86400 * 125, 86400 * 800].map(at), ["just now", "1 minute ago", "1 hour ago", "2 hours ago", "3 days ago", "4 months ago", "2 years ago"]);
  assert.equal(t.ago("0001-01-01T00:00:00Z", now), "never");
  assert.deepEqual([353_000, 3_720_000, 12_300].map(t.duration), ["5m 53s", "1h 2m", "12s"]);
});

test("the page announces every module", () => {
  const ui = new URL("../ui/", import.meta.url);
  const files = ["js/", "js/pages/"].flatMap((d) => readdirSync(new URL(d, ui)).filter((f) => f.endsWith(".js")).map((f) => d + f));
  const named = [...readFileSync(new URL("index.html", ui), "utf8").matchAll(/(?:module" src|modulepreload" href)="(.+?)"/g)].map((m) => m[1]);
  assert.deepEqual(named.sort(), files.sort());
});
