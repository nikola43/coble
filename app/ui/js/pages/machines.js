// A machine is a container that lives long and runs the distribution's own init, so services,
// timers and logins work like on a real computer. The base images have no init: the first machine
// of a distribution installs it and keeps the result as a local image, the next ones start at once.
import { act, exec, filters, get, pull, query, stream } from "../api.js";
import { files } from "../files.js";
import { byName } from "../list.js";
import { card, head, info, logs, stats } from "../tabs.js";
import { terminal } from "../terminal.js";
import { ago, bytes, ports } from "../text.js";
import { button, copyable, dialog, el, empty } from "../ui.js";
import { link, nameOf, openPort, place } from "./containers.js";

const LABEL = "dev.coble.machine", REPO = "coble-machine";
const SYSTEMD = "SIGRTMIN+3";
const NO_CONSOLE = " && ln -sf /dev/null /etc/systemd/system/getty.target"; // there is none, so a login on it only fails

const kinds = {
  apt: { stop: SYSTEMD, install: "export DEBIAN_FRONTEND=noninteractive; apt-get update && apt-get install -y --no-install-recommends systemd systemd-sysv dbus sudo curl ca-certificates iproute2 iputils-ping less nano procps kmod && apt-get clean && rm -rf /var/lib/apt/lists/*" + NO_CONSOLE },
  dnf: { stop: SYSTEMD, install: "dnf install -y --setopt=install_weak_deps=False systemd dbus sudo iproute iputils less nano procps-ng passwd findutils hostname && dnf clean all" + NO_CONSOLE },
  zypper: { stop: SYSTEMD, install: "zypper -n --gpg-auto-import-keys install --no-recommends systemd dbus-1 sudo curl iproute2 iputils less nano procps shadow hostname && zypper clean -a; [ -e /sbin/init ] || ln -s ../lib/systemd/systemd /sbin/init" + NO_CONSOLE },
  // BusyBox init powers off on USR2. There is no real console here, so no logins on one.
  apk: { stop: "SIGUSR2", install: "apk add openrc bash sudo curl iproute2 less nano && sed -i '/^tty/d' /etc/inittab && sed -i 's/^#\\?rc_sys=.*/rc_sys=\"docker\"/' /etc/rc.conf && mkdir -p /run/openrc && touch /run/openrc/softlevel" },
};
const distros = {
  "ubuntu-26.04": ["Ubuntu 26.04 LTS", "ubuntu:26.04", "apt"],
  "ubuntu-24.04": ["Ubuntu 24.04 LTS", "ubuntu:24.04", "apt"],
  "debian-13": ["Debian 13", "debian:13", "apt"],
  "fedora-44": ["Fedora 44", "fedora:44", "dnf"],
  "alpine-3.24": ["Alpine 3.24", "alpine:3.24", "apk"],
  "rocky-10": ["Rocky Linux 10", "rockylinux/rockylinux:10", "dnf"],
  "alma-10": ["AlmaLinux 10", "almalinux:10", "dnf"],
  "opensuse": ["openSUSE Tumbleweed", "opensuse/tumbleweed", "zypper"],
  "kali": ["Kali", "kalilinux/kali-rolling", "apt"],
};

const exists = (path) => act("GET", path).then(() => true, () => false);

/** Installs an init into the base image. The output of the package manager is the progress. */
async function prepare(distro, ui) {
  const [title, base, kind] = distros[distro], { install, stop } = kinds[kind], image = `${REPO}:${distro}`;
  if (await exists(`/images/${image}/json`)) return image;
  // Left over when the app was closed during a setup. Found by name: a label would end up in the
  // image, and from there on every machine.
  await act("DELETE", "/containers/coble-machine-setup?force=1&v=1").catch(() => {});
  if (!await exists(`/images/${base}/json`)) await pull(base, ui);
  // Not as an entrypoint: that would stay in the image, whose first process has to be the init.
  const { Id } = await act("POST", "/containers/create?name=coble-machine-setup", { Image: base, Cmd: ["/bin/sh", "-c", install] });
  try {
    await act("POST", `/containers/${Id}/start`);
    ui.progress(`Setting up ${title}. Only the first machine needs this.`);
    let last = [];
    await new Promise((resolve, reject) => {
      const stopLog = stream("GET", `/containers/${Id}/logs?follow=1&stdout=1&stderr=1`, {
        wake: true,
        out(text) {
          last = [...last, ...text.split(/[\r\n]+/).map((l) => l.trim()).filter(Boolean)].slice(-6);
          if (last.length) ui.progress(last.at(-1).slice(0, 90));
        },
        end: (error) => (error ? reject(error) : resolve()),
      });
      ui.signal.addEventListener("abort", () => { stopLog(); reject("Cancelled"); });
    });
    const { State } = await act("GET", `/containers/${Id}/json`);
    if (State.ExitCode) throw new Error(`Setting up ${title} failed: ${last.join(" ")}`);
    ui.progress("Keeping the result for the next machine…");
    const change = (c) => `&changes=${encodeURIComponent(c)}`;
    await act("POST", `/commit${query({ container: Id, repo: REPO, tag: distro })}${change('CMD ["/sbin/init"]')}${change(`STOPSIGNAL ${stop}`)}`, {});
    return image;
  } finally {
    await act("DELETE", `/containers/${Id}?force=1&v=1`);
  }
}

let me = "";
/** The person's own name and number, so files they share with the Mac keep their owner. */
const account = ({ user, uid }) => ({ user: user.toLowerCase().replace(/[^a-z0-9_-]/g, "").replace(/^[^a-z_]+/, "") || "me", uid: String(uid) });

const ADD_USER = `set -e
if ! id "$1" >/dev/null 2>&1; then
  useradd -m -u "$2" -s /bin/bash "$1" 2>/dev/null || adduser -D -u "$2" -s /bin/bash "$1"
fi
mkdir -p /etc/sudoers.d
printf '%s ALL=(ALL) NOPASSWD: ALL\\n' "$1" > /etc/sudoers.d/coble
chmod 440 /etc/sudoers.d/coble`;

async function start(page, { name, distro, image, share, published, own }) {
  const { exposed, bindings } = ports(published);
  const { Id } = await act("POST", `/containers/create${query({ name })}`, {
    Image: image, Hostname: name, ExposedPorts: exposed, Labels: { [LABEL]: distro, ...(own && { "dev.coble.machine.image": image }) },
    HostConfig: {
      Privileged: true, CgroupnsMode: "private", Tmpfs: { "/run": "", "/run/lock": "" }, PortBindings: bindings,
      RestartPolicy: { Name: "unless-stopped" }, Binds: ["/lib/modules:/lib/modules:ro", ...(share ? ["/Users:/Users"] : [])],
    },
  });
  try {
    await act("POST", `/containers/${Id}/start`);
    const { user, uid } = account(page.app.info);
    const { code, out, err } = await exec(Id, "/bin/sh", "-c", ADD_USER, "sh", user, uid);
    if (code) throw new Error(`Your account could not be made: ${(err || out).trim()}`);
  } catch (error) {
    await act("DELETE", `/containers/${Id}?force=1&v=1`);
    throw error;
  }
  page.app.go("machines", Id, "terminal");
}

const NAME = { id: "name", label: "Name", placeholder: "dev", required: true };
function valid(name) {
  if (!/^[a-z0-9][a-z0-9-]{0,62}$/i.test(name)) throw new Error("A name can only have letters, digits and hyphens");
  return name;
}
const PORTS = { id: "published", label: "Ports", placeholder: "3000:3000, 5432:5432", hint: "What runs on these ports in the machine is reachable at localhost on this Mac. This cannot be changed later." };

const create = (page) => dialog({
  title: "New Machine", action: "Create",
  text: "A Linux system that keeps running and keeps its files, with your account and sudo ready.",
  fields: [
    NAME,
    { id: "distro", label: "Distribution", kind: "choice", options: Object.entries(distros).map(([id, [title]]) => [id, title]) },
    PORTS,
    { id: "share", label: "Show this Mac’s /Users folder in the machine", kind: "check", value: true },
  ],
  async run(v, ui) {
    valid(v.name);
    ports(v.published);
    if (await exists(`/containers/${v.name}/json`)) throw new Error(`There is already a container or machine called “${v.name}”`);
    const image = await prepare(v.distro, ui);
    ui.progress("Starting…");
    await start(page, { ...v, image });
  },
});

const clone = (page, r) => dialog({
  title: `Clone “${r.name}”`, action: "Clone", text: "Makes a second machine with the same files. This one pauses for a moment.",
  fields: [{ ...NAME, value: `${r.name}-copy` }, PORTS],
  async run({ name, published }, ui) {
    valid(name);
    ports(published);
    ui.progress("Copying…");
    const tag = `clone-${name.toLowerCase()}-${Date.now().toString(36)}`;
    await act("POST", `/commit${query({ container: r.key, repo: REPO, tag })}`, {});
    ui.progress("Starting…");
    const share = r.data.Mounts.some((m) => m.Destination === "/Users");
    try {
      await start(page, { name, published, share, distro: r.data.Labels[LABEL], image: `${REPO}:${tag}`, own: true });
    } catch (error) {
      await act("DELETE", `/images/${REPO}:${tag}`).catch(() => {});
      throw error;
    }
  },
});

const remove = (page, r) => dialog({
  title: `Delete the machine “${r.name}”?`, text: "All its files and everything installed in it are deleted for good. What is in /Users on this Mac stays.",
  action: "Delete", danger: true,
  async run() {
    await act("DELETE", `/containers/${r.key}?force=1&v=1`);
    const image = r.data.Labels["dev.coble.machine.image"];
    // Another clone may still be based on it. Then the engine refuses, and that is right.
    if (image) await act("DELETE", `/images/${image}`).catch(() => {});
    await page.refresh();
  },
});

const post = (page, r, verb) => page.work(r.key, () => act("POST", `/containers/${r.key}/${verb}`));

function row(c) {
  const on = c.State === "running", title = distros[c.Labels[LABEL]]?.[0] ?? c.Labels[LABEL];
  const self = {
    key: c.Id, name: nameOf(c), detail: `${title} · ${on ? "running" : "stopped"}`, icon: "monitor", tone: on ? "on" : "", data: { ...c, title },
    remove: (page) => remove(page, self),
    actions: (page) => [
      on ? { label: `Stop ${nameOf(c)}`, icon: "square", run: () => post(page, self, "stop") } : { label: `Start ${nameOf(c)}`, icon: "play", run: () => post(page, self, "start") },
    ],
    menu: (page) => [
      { label: "Open Terminal", icon: "square-terminal", disabled: !on, run: () => page.select(c.Id, "terminal") },
      { label: "Restart", icon: "rotate-cw", disabled: !on, run: () => post(page, self, "restart") },
      { label: "Clone…", icon: "copy-plus", run: () => clone(page, self) },
      null,
      { label: "Delete…", icon: "trash-2", danger: true, run: () => remove(page, self) },
    ],
  };
  return self;
}

const live = (r) => (r.data.State === "running" ? r.key : null);

export const machines = {
  id: "machines", title: "Machines", icon: "monitor", kinds: ["container"],
  sorts: [{ id: "name", label: "Name", compare: byName }, { id: "new", label: "Newest first", compare: (a, b) => b.data.Created - a.data.Created }],
  add: { label: "New Machine", run: create },
  load: async (_, page) => {
    me = account(page.app.info).user;
    return [{ rows: (await get(`/containers/json${filters({ label: [LABEL] })}&all=1`)).map(row) }];
  },
  subtitle: ([{ rows }]) => `${rows.filter(live).length} running`,
  tabs: () => [
    info(async (r, page) => {
      const c = await get(`/containers/${r.key}/json?size=1`), on = live(r);
      return [
        head({
          picture: "monitor", tone: r.tone, name: r.name, state: on ? `Running, started ${ago(c.State.StartedAt)}` : `Stopped ${ago(c.State.FinishedAt)}`,
          actions: on
            ? [button("Stop", () => post(page, r, "stop"), { icon: "square" }), button("Clone", () => clone(page, r), { icon: "copy-plus" })]
            : [button("Start", () => post(page, r, "start"), { icon: "play", kind: "primary" })],
        }),
        card(null, [
          ["System", r.data.title], ["Your account", me], ["Created", ago(c.Created)], ["Own files", bytes(c.SizeRw ?? 0)],
          ["Address", Object.values(c.NetworkSettings.Networks ?? {}).map((n) => n.IPAddress).filter(Boolean).map((ip) => copyable(ip))],
          ["Mac folders", c.Mounts.filter((m) => m.Type === "bind" && m.Destination !== "/lib/modules").map((m) => m.Destination)],
        ]),
        card("Ports", Object.entries(c.HostConfig.PortBindings ?? {}).map(([inside, to]) => [inside, to.map((b) => (on && inside.endsWith("/tcp") ? link(`localhost:${b.HostPort}`, () => openPort(+b.HostPort)) : `localhost:${b.HostPort}`))])),
        el("div.example", {}, el("p", {}, "From a terminal on this Mac:"), copyable(`docker exec -it ${r.name} su - ${me}`)),
      ];
    }),
    stats(live),
    logs((r) => [{ id: r.key, running: !!live(r) }]),
    terminal((r) => live(r) && { container: r.key, user: me }, (r, page) => post(page, r, "start")),
    files(place),
  ],
  nothing: (page) => empty("monitor", "No machines", "A machine is a whole Linux system with services, packages and your account. It keeps everything until you delete it.",
    button("New Machine", () => create(page), { kind: "primary" })),
};
