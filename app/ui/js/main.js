import { get, invoke, listen } from "./api.js";
import { ListPage } from "./list.js";
import { palette } from "./palette.js";
import { builds } from "./pages/builds.js";
import { commands } from "./pages/commands.js";
import { containers } from "./pages/containers.js";
import { devices } from "./pages/devices.js";
import { images } from "./pages/images.js";
import { pods, services } from "./pages/kubernetes.js";
import { machines } from "./pages/machines.js";
import { networks } from "./pages/networks.js";
import { overview } from "./pages/overview.js";
import { settings } from "./pages/settings.js";
import { volumes } from "./pages/volumes.js";
import { both, bytes } from "./text.js";
import { boat, button, dialog, el, empty, harbour, icon, meter, round, say, spinner } from "./ui.js";

const sections = [
  [null, [overview]],
  ["Docker", [containers, volumes, images, builds, networks]],
  ["Kubernetes", [pods, services]],
  ["Linux", [machines]],
  ["Coble", [commands, devices, settings]],
];
const pages = sections.flatMap(([, list]) => list);
[overview, containers, volumes, images, builds, networks, pods, services, machines, commands].forEach((p, i) => { p.keys = `⌘${(i + 1) % 10}`; });
settings.keys = "⌘,";
const main = document.getElementById("main"), sidebar = document.getElementById("sidebar");
let page = null, view = null, stale = false, soon = 0;
const news = new Set();

const app = {
  info: null, state: "asleep",
  /** What the engine is, and how much it may take. Null until it has been asked. */
  facts: null, limits: null,
  /** Shows a page and, with a key, what is selected on it. */
  async go(id, key, tab) {
    show(id);
    const now = view;
    if (key) now.select?.(key, tab);
    await now.refresh?.();
    if (key && now === view) now.select?.(key, tab);
  },
  choose: (key, label) => view.choose?.(key, label),
  command,
  /** What runs, in words: { text: "2 containers and 1 machine" }. */
  count,
  /** What a page shows while there is no engine to ask. */
  asleep() {
    if (app.state === "starting") return el("div.empty", {}, spinner("Starting"), el("h2", {}, "Starting…"));
    if (app.state === "stopping") return el("div.empty", {}, spinner("Stopping"), el("h2", {}, "Stopping…"));
    return empty(harbour(), "The engine is asleep", "It uses no memory now. It wakes up with the first docker command, or here.",
      button("Start Engine", () => power(true), { kind: "primary", icon: "play" }));
  },
};

function show(id) {
  if (page?.id === id) return;
  view?.close?.();
  page = pages.find((p) => p.id === id) ?? overview;
  for (const b of sidebar.querySelectorAll("[data-page]")) {
    if (b.dataset.page !== page.id) { b.removeAttribute("aria-current"); continue; }
    b.ariaCurrent = "page";
    b.scrollIntoView({ block: "nearest" });
  }
  view = page.mount ? page.mount(main, app) : new ListPage(page, main, app);
  remember();
}

const remember = () => invoke("remember", { page: page.id, sidebar: !document.body.classList.contains("no-sidebar") });

const power = async (on) => {
  try {
    await invoke("power", { on });
  } catch (error) {
    say(error, { bad: true });
  }
};

async function stop() {
  const running = app.state === "running" && await count();
  if (!running?.text) return power(false);
  dialog({
    title: "Stop the engine?", action: "Stop", danger: true, run: () => invoke("power", { on: false }),
    text: `${running.text} will be stopped. Those that are set to start again come back with the engine.`,
  });
}

const search = () => palette(app, pages, [
  ["New Container…", "box", "new:containers", "⌘N", "create run start"],
  ["Pull Image…", "download", "new:images", "⇧⌘N", "download"],
  ["New Machine…", "monitor", "new:machines", "", "create linux ubuntu debian fedora alpine"],
  ["New Volume…", "hard-drive", "new:volumes", "", "create"],
  ["New Network…", "network", "new:networks", "", "create"],
  ...(app.state === "running" ? [
    ["Free Up Space…", "brush-cleaning", "free", "", "disk prune clean delete unused"],
    ["Stop Engine…", "power", "engine:stop", "", "off sleep"],
  ] : [["Start Engine", "play", "engine:start", "", "on wake"]]),
  ["Show or Hide the Sidebar", "panel-left", "sidebar", "⌃⌘S", ""],
]);

/** What the menu bar, the app menu and the search ask for. */
function command(text) {
  const [verb, what, key] = text.split(":");
  if (verb !== "trouble" && document.querySelector("dialog[open]")) return; // answer that first
  if (verb === "page") app.go(what);
  else if (verb === "show") app.go(what, key);
  else if (verb === "new") {
    app.go(what);
    view.add?.();
  }
  else if (verb === "trouble") say(text.slice(8), { bad: true });
  else if (text === "engine:start") power(true);
  else if (text === "engine:stop") stop();
  else if (verb === "free") {
    app.go("overview");
    view.free();
  }
  else if (verb === "search" || (verb === "find" && !view.find)) search();
  else if (verb === "find") view.find();
  else if (verb === "refresh") view.refresh?.();
  else if (verb === "sidebar") toggleSidebar();
}

function toggleSidebar() {
  document.body.classList.toggle("no-sidebar");
  remember();
}

// The sidebar, and the engine at its foot.
const title = el("strong", { role: "status" }), detail = el("span", {}), ship = el("span.ship", {}), control = el("span", {}), level = meter(0);
const counts = {};
const place = (p) => el("button", { type: "button", "data-page": p.id, onclick: () => app.go(p.id) }, icon(p.icon), el("span", {}, p.title), counts[p.id] = el("span.count", {}));
sidebar.append(
  el("div.bar", { "data-tauri-drag-region": "deep" }, round("Hide Sidebar", "panel-left", toggleSidebar)),
  el("button.search-all", { type: "button", onclick: search }, icon("search"), el("span", {}, "Search"), el("kbd", {}, "⌘K")),
  el("div.sections", { "data-tauri-drag-region": true }, sections.map(([name, list]) => el("section", {}, name && el("h2", {}, name), list.map(place)))),
  el("footer", {}, ship, el("div", {}, title, detail), control, level));
document.body.append(round("Show Sidebar", "panel-left", toggleSidebar, { id: "show-sidebar" }));

function drawEngine() {
  const { state } = app;
  document.body.dataset.engine = state;
  title.textContent = { asleep: "Asleep", starting: "Starting…", running: "Running", stopping: "Stopping…" }[state];
  if (state !== "running") {
    detail.textContent = state === "asleep" ? "No memory in use" : "";
    level.firstChild.style.width = 0;
  }
  control.replaceChildren(state === "asleep" ? round("Start Engine", "play", () => power(true))
    : state === "running" ? round("Stop Engine", "power", stop) : spinner());
}

async function readMemory() {
  if (app.state !== "running" || document.hidden) return;
  const status = await invoke("status").catch(() => null);
  if (!status || app.state !== "running") return;
  detail.textContent = `${bytes(status.bytes)} of memory`;
  if (app.limits) level.firstChild.style.width = `${Math.min(100, (status.bytes / app.limits.memory) * 100).toFixed(1)}%`;
}

/** How many run, next to the pages where they are, and in words. The boat carries the first three. */
async function count() {
  let on = [];
  if (app.state === "running") {
    try {
      on = await get("/containers/json");
    } catch { return; } // its own event follows
  }
  const pod = (c) => c.Labels["io.kubernetes.docker.type"] === "podsandbox", machine = (c) => "dev.coble.machine" in c.Labels;
  const now = { machines: on.filter(machine).length, pods: on.filter(pod).length, containers: on.filter((c) => !pod(c) && !machine(c)).length };
  for (const [id, n] of Object.entries(now)) {
    counts[id].textContent = n || "";
    counts[id].ariaLabel = n ? `${n} running` : null;
  }
  const cargo = Math.min(3, now.containers + now.machines);
  if (ship.dataset.cargo !== String(cargo)) ship.replaceChildren(boat(cargo));
  ship.dataset.cargo = cargo;
  return { text: both(now.containers, now.machines) };
}

function changed(kind) {
  if (document.hidden) {
    stale = true;
    return;
  }
  // One command causes several events. The list is read once they have settled.
  news.add(kind);
  clearTimeout(soon);
  soon = setTimeout(() => {
    if (news.has("container")) count();
    if (page.kinds?.some((k) => news.has(k))) view.refresh();
    news.clear();
  }, 120);
}

async function setState(state) {
  app.state = state;
  drawEngine();
  count();
  if (state === "running") {
    app.facts = await get("/info").catch(() => null);
    app.limits = app.facts && { cpus: app.facts.NCPU, memory: app.facts.MemTotal };
  } else app.facts = null;
  readMemory();
  view?.refresh?.();
}

listen("engine", setState);
listen("changed", changed);
listen("menu", command);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) return;
  readMemory();
  if (stale) {
    count();
    view.refresh?.();
  }
  stale = false;
});
// The web view's own menu offers things like "Reload", which mean nothing here.
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input, textarea, .terminal") && !getSelection().toString()) e.preventDefault();
});
setInterval(readMemory, 4000);
// "3 minutes ago" is only true for a minute.
setInterval(() => document.hidden || view.refresh?.(), 60_000);

app.info = await invoke("ready");
document.body.classList.toggle("no-sidebar", !app.info.sidebar);
app.state = app.info.state;
drawEngine();
show(app.info.page);
setState(app.state);
if (app.info.action) command(app.info.action);
