import { act, filters, get, invoke, pull, query } from "../api.js";
import { files } from "../files.js";
import { byName } from "../list.js";
import { card, fold, info, logs, things } from "../tabs.js";
import { terminal } from "../terminal.js";
import { removeCluster } from "./kubernetes.js";
import { ago, env, mounts, plural, ports, state, words } from "../text.js";
import { button, copy, copyable, dialog, el, empty, thing } from "../ui.js";

const PROJECT = "com.docker.compose.project", SERVICE = "com.docker.compose.service", POD = "io.kubernetes.pod.name";
/** Where the engine keeps the files of a running container. */
const rootOf = (id) => `/var/lib/docker/rootfs/overlayfs/${id}`;
export const nameOf = (c) => c.Names[0]?.slice(1) ?? c.Id.slice(0, 12);
export const openPort = (port, guest = false) => invoke("open_port", { port, guest });
export const link = (label, run) => el("button.link", { type: "button", onclick: run }, label);

const published = (c) => [...new Set(c.Ports.filter((p) => p.PublicPort && p.Type === "tcp").map((p) => p.PublicPort))].sort((a, b) => a - b);
const running = (c) => c.State === "running" || c.State === "paused" || c.State === "restarting";

/** What its flag is made from. Kubernetes names images by number, so there it is the container's name. */
export const cloth = (c) => (c.Image.startsWith("sha256:") ? c.Labels["io.kubernetes.container.name"] ?? nameOf(c) : c.Image);

const post = (id, verb) => act("POST", `/containers/${id}/${verb}`);
const each = (rows, verb) => Promise.all(rows.map((r) => post(r.data.Id, verb)));

function row(c) {
  const name = nameOf(c), service = c.Labels[SERVICE], number = +c.Labels["com.docker.compose.container-number"], pod = c.Labels[POD];
  const on = running(c), code = /^Exited \((\d+)\)/.exec(c.Status)?.[1];
  const sick = /\(unhealthy\)/.test(c.Status);
  const open = on ? published(c) : [];
  const how = c.State === "paused" ? "paused" : c.State === "restarting" ? "restarting again and again"
    : sick ? "unhealthy" : on ? "" : c.State === "created" ? "never started" : code > 0 ? `stopped with code ${code}` : "stopped";
  const self = {
    key: c.Id, name, title: pod ? c.Labels["io.kubernetes.container.name"] : service ? (number > 1 ? `${service} ${number}` : service) : name,
    detail: [pod ?? short(c.Image), how].filter(Boolean).join(" · "), links: open.map((p) => ({ label: `:${p}`, why: `Open localhost:${p}`, run: () => openPort(p) })),
    sign: { flags: [cloth(c)], dot: true }, state: state(c.Status),
    tone: sick || c.State === "restarting" ? "bad" : c.State === "paused" ? "warn" : on ? "on" : "", data: c,
    remove: (page) => removeContainers([self], page),
    buttons: (page) => [
      open.length && { label: `Open :${open[0]}`, icon: "arrow-up-right", kind: "primary", why: `Open localhost:${open[0]}`, run: () => openPort(open[0]) },
      c.State === "paused" && { label: "Resume", icon: "play", kind: "primary", run: () => page.work(c.Id, () => post(c.Id, "unpause")) },
      on && { label: "Restart", icon: "rotate-cw", run: () => page.work(c.Id, () => post(c.Id, "restart")) },
      on ? { label: "Stop", icon: "square", run: () => page.work(c.Id, () => post(c.Id, "stop")) }
        : { label: "Start", icon: "play", kind: "primary", run: () => page.work(c.Id, () => post(c.Id, "start")) },
    ],
    actions: (page) => [on
      ? { label: `Stop ${name}`, icon: "square", run: () => page.work(c.Id, () => post(c.Id, "stop")) }
      : { label: `Start ${name}`, icon: "play", run: () => page.work(c.Id, () => post(c.Id, "start")) }],
    menu: (page) => [
      ...open.map((p) => ({ label: `Open localhost:${p}`, icon: "external-link", run: () => openPort(p) })),
      open.length ? null : undefined,
      { label: "Restart", icon: "rotate-cw", run: () => page.work(c.Id, () => post(c.Id, "restart")) },
      c.State === "paused"
        ? { label: "Resume", icon: "play", run: () => page.work(c.Id, () => post(c.Id, "unpause")) }
        : { label: "Pause", icon: "pause", disabled: c.State !== "running", run: () => page.work(c.Id, () => post(c.Id, "pause")) },
      { label: "Kill", icon: "x", disabled: !on, run: () => page.work(c.Id, () => post(c.Id, "kill")) },
      null,
      { label: "Copy Name", icon: "copy", run: () => copy(name) },
      { label: "Copy ID", icon: "copy", run: () => copy(c.Id) },
      { label: "Copy Shell Command", icon: "square-terminal", run: () => copy(`docker exec -it ${name} sh`) },
      null,
      { label: "Delete…", icon: "trash-2", danger: true, run: () => self.remove(page) },
    ].filter((i) => i !== undefined),
  };
  return self;
}

/** "docker.io/library/nginx:alpine@sha256:…" → "nginx:alpine" */
export const short = (image) => image.replace(/@sha256:[0-9a-f]+$/, "").replace(/^docker\.io\/(library\/)?/, "").replace(/^sha256:([0-9a-f]{12}).*/, "$1");

function project(name, list) {
  const rows = list.map(row).sort(byName), key = `project:${name}`;
  const on = rows.filter((r) => running(r.data)), off = rows.filter((r) => !running(r.data));
  const folder = list[0].Labels["com.docker.compose.project.working_dir"];
  const self = {
    key, name, detail: on.length ? `${on.length} of ${rows.length} running` : "stopped",
    state: `Compose project, ${on.length ? `${on.length} of ${plural(rows.length, "container")} running` : "stopped"}`,
    sign: { flags: rows.map((r) => r.sign.flags[0]), dot: true }, tone: rows.some((r) => r.tone === "bad") ? "bad" : on.length ? "on" : "",
    children: rows, data: { name, folder, list },
    buttons: (page) => [
      on.length && { label: "Restart All", icon: "rotate-cw", run: () => page.work(key, () => each(on, "restart")) },
      on.length && { label: "Stop All", icon: "square", run: () => page.work(key, () => each(on, "stop")) },
      off.length && { label: on.length ? "Start the Rest" : "Start All", icon: "play", kind: on.length ? "" : "primary", run: () => page.work(key, () => each(off, "start")) },
    ],
    // Stopped ones may be hidden in the list, but they go too and have to be in the question.
    remove: async (page) => removeContainers((await get(`/containers/json${filters({ label: [`${PROJECT}=${name}`] })}&all=1`)).map(row), page, name),
    actions: (page) => [on.length
      ? { label: `Stop all of ${name}`, icon: "square", run: () => page.work(key, () => each(on, "stop")) }
      : { label: `Start all of ${name}`, icon: "play", run: () => page.work(key, () => each(off, "start")) }],
    menu: (page) => [
      { label: "Start All", icon: "play", disabled: !off.length, run: () => page.work(key, () => each(off, "start")) },
      { label: "Stop All", icon: "square", disabled: !on.length, run: () => page.work(key, () => each(on, "stop")) },
      { label: "Restart All", icon: "rotate-cw", disabled: !on.length, run: () => page.work(key, () => each(on, "restart")) },
      null,
      { label: "Show Folder in Finder", icon: "folder", disabled: !folder, run: () => page.work(key, () => invoke("reveal", { path: folder })) },
      null,
      { label: "Delete…", icon: "trash-2", danger: true, run: () => self.remove(page) },
    ],
  };
  return self;
}

function removeContainers(rows, page, name) {
  const one = rows.length === 1 && !name, title = one ? rows[0].name : name;
  dialog({
    title: one ? `Delete the container “${title}”?` : `Delete the project “${title}”?`,
    text: [
      one ? "It is stopped first if it runs. Everything written inside it is lost, and so are its unnamed volumes."
        : `Its ${plural(rows.length, "container")} and its networks are deleted. Everything written inside the containers is lost, and so are their unnamed volumes.`,
      "Named volumes and images stay.",
    ],
    action: "Delete", danger: true,
    async run() {
      await Promise.all(rows.map((r) => act("DELETE", `/containers/${r.data.Id}?force=1&v=1`)));
      if (name) {
        const networks = await act("GET", `/networks${filters({ label: [`${PROJECT}=${name}`] })}`);
        await Promise.all(networks.map((n) => act("DELETE", `/networks/${n.Id}`)));
      }
      await page.refresh();
    },
  });
}

/** @param preset values for the form, for example from an image */
export async function newContainer(page, preset = {}) {
  const local = (await get("/images/json").catch(() => [])).flatMap((i) => i.RepoTags ?? []).map(short).sort();
  dialog({
    title: "New Container", action: "Create and Start",
    fields: [
      { id: "image", label: "Image", placeholder: "nginx:alpine", required: true, value: preset.image, list: local, hint: "Downloaded first when it is not here yet." },
      { id: "name", label: "Name", placeholder: "Chosen for you" },
      { id: "ports", label: "Ports", placeholder: "8080:80", value: preset.ports, hint: "Port on this Mac, then port in the container." },
      { id: "mounts", label: "Volumes", kind: "area", more: true, value: preset.mounts, placeholder: "data:/var/lib/data\n~/site:/usr/share/nginx/html:ro", hint: "One per line: a volume name or a folder on this Mac, then where it appears." },
      { id: "env", label: "Variables", kind: "area", more: true, value: preset.env, placeholder: "NAME=value", hint: "One per line." },
      { id: "command", label: "Command", more: true, placeholder: "The image’s own" },
      { id: "again", label: "Start it again whenever the engine starts", kind: "check", more: true },
    ],
    async run(v, ui) {
      const { exposed, bindings } = ports(v.ports), command = words(v.command);
      const body = {
        Image: v.image, Env: env(v.env), Cmd: command.length ? command : undefined, ExposedPorts: exposed,
        // An open input keeps images alive whose only program is a shell.
        OpenStdin: true,
        HostConfig: {
          PortBindings: bindings, Binds: mounts(v.mounts, page.app.info.home),
          RestartPolicy: { Name: v.again ? "unless-stopped" : "no" },
        },
      };
      const path = v.image.split("/").map(encodeURIComponent).join("/");
      if (!await act("GET", `/images/${path}/json`).then(() => true, () => false)) await pull(v.image, ui);
      ui.progress("Starting…");
      const { Id } = await act("POST", `/containers/create${query({ name: v.name })}`, body);
      try {
        await post(Id, "start");
      } catch (error) {
        await act("DELETE", `/containers/${Id}?force=1&v=1`);
        const taken = /:(\d+) failed: port is already allocated/.exec(error)?.[1];
        throw taken ? new Error(`Port ${taken} is already taken by another container`) : error;
      }
      page.app.go("containers", Id);
    },
  });
}

/** The way to a container from another place. @param c a row of the list, or what the engine says about it */
export function visit(c, page, text) {
  const r = c.sign ? c : row(c), to = "dev.coble.machine" in r.data.Labels ? "machines" : "containers";
  return thing({ ...r.sign, tone: r.tone }, c.sign || POD in r.data.Labels ? r.title : r.name, text ?? [r.detail, ...r.links.map((l) => l.label)].join(" · "), () => page.app.go(to, r.key));
}

const live = (r) => (r.data.State === "running" ? r.data.Id : null);
export const place = (r) => live(r) && {
  root: rootOf(live(r)), name: r.name, mounts: r.data.Mounts.filter((m) => m.Source).map((m) => ({ at: m.Destination, root: m.Source })),
};

async function details(r, page) {
  const c = await get(`/containers/${r.key}/json`);
  const s = c.State, on = s.Running;
  const bound = Object.entries({ ...c.Config.ExposedPorts, ...c.NetworkSettings.Ports }).map(([inside, to]) => {
    const outside = [...new Set((Array.isArray(to) ? to : []).map((b) => b.HostPort))];
    if (!outside.length) return [inside, "only reachable from other containers"];
    return [inside, outside.map((p) => (inside.endsWith("/tcp") && on ? link(`localhost:${p}`, () => openPort(+p)) : `localhost:${p}`))];
  });
  const retry = c.HostConfig.RestartPolicy?.Name;
  return [
    card(null, [
      ["Name", copyable(r.name)],
      ["Problem", s.Error || (s.OOMKilled && "It ran out of memory")],
      ["Health", s.Health && s.Health.Status !== "none" ? s.Health.Status : null],
      ["Image", link(short(c.Config.Image), () => page.app.go("images", c.Image))],
      ["ID", copyable(c.Id, c.Id.slice(0, 12))],
      ["Created", ago(c.Created)],
      ["Command", copyable([c.Path, ...c.Args].join(" "))],
      ["Starts again", { always: "always", "unless-stopped": "with the engine", "on-failure": "after a failure" }[retry] ?? "no"],
      ["Rights", c.HostConfig.Privileged ? "privileged" : null],
    ]),
    card("Ports", bound),
    card("Networks", Object.entries(c.NetworkSettings.Networks ?? {}).map(([name, n]) => [name, n.IPAddress ? copyable(n.IPAddress) : name === "host" ? "shares the engine’s network" : "not connected"])),
    card("Volumes", c.Mounts.map((m) => [m.Destination, [
      m.Type === "volume" ? link(m.Name, () => page.app.go("volumes", m.Name))
        : m.Source.startsWith("/Users/") || m.Source.startsWith("/Volumes/") ? link(m.Source, () => page.work(r.key, () => invoke("reveal", { path: m.Source })))
        : m.Source || m.Type,
      !m.RW && "read-only",
    ].filter(Boolean)])),
    fold("Environment", (c.Config.Env ?? []).map((v) => [v.slice(0, v.indexOf("=")), copyable(v.slice(v.indexOf("=") + 1))])),
    fold("Labels", Object.entries(c.Config.Labels ?? {})),
  ];
}

const containerTabs = [
  info(details, live),
  logs((r) => [{ id: r.data.Id, running: r.data.State === "running" }]),
  terminal((r) => live(r) && { container: live(r) }, (r, page) => page.work(r.key, () => post(r.key, "start"))),
  files(place),
];

const projectTabs = [
  info(async (r, page) => [
    things("Services", r.children.map((c) => visit(c, page))),
    card(null, [
      ["Folder", r.data.folder && link(r.data.folder, () => page.work(r.key, () => invoke("reveal", { path: r.data.folder })))],
      ["Files", r.data.list[0].Labels["com.docker.compose.project.config_files"]?.split(",")],
    ]),
  ]),
  logs((r) => r.children.map((c) => ({ id: c.data.Id, name: c.title, running: c.data.State === "running" }))),
];

const kubernetesTabs = [info(async (r, page) => [things("Containers of the cluster", r.children.map((c) => visit(c, page)))])];

export const containers = {
  id: "containers", title: "Containers", icon: "box", kinds: ["container"],
  sorts: [
    { id: "name", label: "Name", compare: byName },
    { id: "state", label: "Running first", compare: (a, b) => !!b.tone - !!a.tone || byName(a, b) },
    { id: "new", label: "Newest first", compare: (a, b) => newest(b) - newest(a) },
  ],
  options: [{ id: "stopped", label: "Show stopped containers", value: true }],
  add: { label: "New Container", run: (page) => newContainer(page) },
  async load({ stopped }) {
    const all = await get(`/containers/json?all=${stopped ? 1 : 0}`);
    const projects = new Map(), alone = [], cluster = [];
    for (const c of all) {
      const l = c.Labels;
      if ("dev.coble.machine" in l) continue;
      if ("io.kubernetes.pod.namespace" in l || "dev.coble.kubernetes" in l) {
        if (l["io.kubernetes.docker.type"] !== "podsandbox") cluster.push(c);
      } else if (l[PROJECT]) projects.set(l[PROJECT], [...(projects.get(l[PROJECT]) ?? []), c]);
      else alone.push(row(c));
    }
    const rows = [...[...projects].map(([name, list]) => project(name, list)), ...alone];
    if (cluster.length) {
      const children = cluster.map((c) => {
        const r = row(c), l = c.Labels;
        if (l[POD]) return { ...r, name: l[POD] };
        return Object.assign(r, { title: "k3s", remove: removeCluster }); // the menu of `r` calls it too
      });
      rows.push({
        key: "kubernetes", name: "Kubernetes", sign: { icon: "boxes", dot: true }, tone: cluster.some(running) ? "on" : "", children,
        detail: `${cluster.filter(running).length} of ${cluster.length} running`, state: `One node, ${plural(cluster.filter(running).length, "container")} running`, data: {},
        buttons: (page) => [{ label: "Show Pods", icon: "boxes", run: () => page.app.go("pods") }],
        remove: removeCluster,
        menu: (page) => [
          { label: "Show Pods", icon: "boxes", run: () => page.app.go("pods") },
          null,
          { label: "Delete…", icon: "trash-2", danger: true, run: () => removeCluster(page) },
        ],
      });
    }
    return [{ rows }];
  },
  subtitle([{ rows }]) {
    const on = rows.flatMap((r) => r.children ?? [r]).filter((r) => running(r.data)).length;
    return `${on} running`;
  },
  tabs: (r) => (r.key === "kubernetes" ? kubernetesTabs : r.children ? projectTabs : containerTabs),
  nothing: (page) => empty("box", "No containers", "Make one here, or run “docker run -d -p 8080:80 nginx” in a terminal.",
    button("New Container", () => newContainer(page), { kind: "primary" })),
};

const newest = (r) => Math.max(...(r.children ?? [r]).map((c) => c.data.Created));
