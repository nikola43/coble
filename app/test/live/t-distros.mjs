// Sets up every distribution with the app's own commands, in parallel, and looks whether the init
// comes up, the account works and the machine stops by itself. usage: node t-distros.mjs [id ...]
import { readFileSync } from "node:fs";
import { execFile } from "node:child_process";
const S = import.meta.dirname, source = readFileSync(`${S}/repo/app/ui/js/pages/machines.js`, "utf8");
const cut = (from, to) => source.slice(source.indexOf(from), source.indexOf(to));
const { kinds, distros, ADD_USER } = new Function(`${cut("const SYSTEMD", "const exists")}${cut("const ADD_USER", "async function start(")}return { kinds, distros, ADD_USER };`)();
const docker = (...args) => new Promise((resolve) => execFile(`${S}/d.sh`, args, { maxBuffer: 1e9 }, (error, out, err) => resolve({ ok: !error, code: error?.code, out: out.trim(), err: err.trim() })));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const only = process.argv.slice(2);
await Promise.all(Object.entries(distros).filter(([id]) => !only.length || only.includes(id)).map(async ([id, [title, base, kind]]) => {
  const t = Date.now(), took = () => `${((Date.now() - t) / 1000).toFixed(0)} s`, name = `try-${id.replace(".", "-")}`;
  const say = (text) => console.log(`${title.padEnd(20)} ${text}`);
  await docker("rm", "-f", `${name}-setup`, name);
  const setup = await docker("run", "--name", `${name}-setup`, base, "/bin/sh", "-c", kinds[kind].install);
  if (!setup.ok) { await docker("rm", "-f", `${name}-setup`); return say(`SETUP FAILED after ${took()}: ${(setup.err || setup.out).split("\n").slice(-4).join(" | ")}`); }
  const ready = took();
  const image = `try-machine:${id}`;
  await docker("commit", "-c", 'CMD ["/sbin/init"]', "-c", `STOPSIGNAL ${kinds[kind].stop}`, `${name}-setup`, image);
  await docker("rm", "-f", `${name}-setup`);
  const run = await docker("run", "-d", "--name", name, "--hostname", name, "--privileged", "--cgroupns", "private", "--tmpfs", "/run", "--tmpfs", "/run/lock", "-v", "/lib/modules:/lib/modules:ro", image);
  if (!run.ok) return say(`START FAILED: ${run.err}`);
  const user = await docker("exec", name, "/bin/sh", "-c", ADD_USER, "sh", "sam", "501");
  let state = "";
  for (let i = 0; i < 40; i++) {
    state = (await docker("exec", name, "/bin/sh", "-c", "if command -v systemctl >/dev/null; then systemctl is-system-running; else rc-status -r 2>&1; fi")).out;
    if (/running|degraded|default/.test(state)) break;
    await sleep(500);
  }
  if (state !== "default") { // what fails again and again is only given up after a few seconds
    await sleep(8000);
    state = (await docker("exec", name, "systemctl", "is-system-running")).out;
  }
  const failed = state === "degraded" ? (await docker("exec", name, "systemctl", "--failed", "--no-legend", "--plain")).out.replace(/\s+/g, " ") : "";
  const login = await docker("exec", "-u", "sam", name, "/bin/sh", "-c", 'cd; s=$(getent passwd "$(id -u)" | cut -d: -f7); exec "${s:-sh}" -lc \'echo "$(whoami) $(id -u) $(sudo -n id -u) $PWD $0"\'');
  const web = await docker("exec", name, "/bin/sh", "-c", "getent hosts example.com >/dev/null && echo names-work");
  const s = Date.now(), stop = await docker("stop", "-t", "20", name), stopped = Date.now() - s;
  const exit = (await docker("inspect", "-f", "{{.State.ExitCode}}", name)).out;
  say(`setup ${ready}, account ${user.ok ? "ok" : `FAILED ${user.err}`}, init ${state}${failed && ` (${failed})`}, login: ${login.out || login.err}, ${web.out || "NO DNS"}, stop ${stopped} ms${stop.ok ? "" : " FAILED"} code ${exit}`);
  await docker("rm", "-f", name); await docker("rmi", image, base);
}));
