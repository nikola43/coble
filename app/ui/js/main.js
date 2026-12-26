import { get, invoke, listen } from "./api.js";
import { ListPage } from "./list.js";
import { activity } from "./pages/activity.js";
import { builds } from "./pages/builds.js";
import { commands } from "./pages/commands.js";
import { containers } from "./pages/containers.js";
import { devices } from "./pages/devices.js";
import { images } from "./pages/images.js";
import { pods, services } from "./pages/kubernetes.js";
import { machines } from "./pages/machines.js";
import { networks } from "./pages/networks.js";
import { volumes } from "./pages/volumes.js";
import { bytes, plural } from "./text.js";
import { button, dialog, el, empty, icon, round, say, spinner } from "./ui.js";

const sections = [
  ["Docker", [containers, volumes, images, builds, networks]],
  ["Kubernetes", [pods, services]],
  ["Linux", [machines]],
  ["General", [activity, commands, devices]],
];
const pages = sections.flatMap(([, list]) => list);
const main = document.getElementById("main"), sidebar = document.getElementById("sidebar");
let page = null, view = null, stale = false, soon = 0;

const app = {
  info: null, state: "asleep",
  /** Shows a page and, with a key, what is selected on it. */
  async go(id, key, tab) {
    show(id);
    const now = view;
    if (key) now.select?.(key, tab);
    await now.refresh?.();
    if (key && now === view) now.select?.(key, tab);
  },
  /** What a page shows while there is no engine to ask. */
  asleep() {
    if (app.state === "starting") return el("div.empty", {}, spinner("Starting"), el("h2", {}, "Starting…"));
    if (app.state === "stopping") return el("div.empty", {}, spinner("Stopping"), el("h2", {}, "Stopping…"));
    return empty("moon", "The engine is asleep", "It uses no memory now. It wakes up with the first docker command, or here.",
      button("Start Engine", () => power(true), { kind: "primary" }));
  },
};

function show(id) {
  if (page?.id === id) return;
  view?.close?.();
  page = pages.find((p) => p.id === id) ?? containers;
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
  const running = app.state === "running" ? (await get("/containers/json").catch(() => [])).length : 0;
  if (!running) return power(false);
  dialog({
    title: "Stop the engine?", action: "Stop", danger: true, run: () => invoke("power", { on: false }),
    text: `${plural(running, "container")} will be stopped. Those that are set to start again come back with the engine.`,
  });
}

/** What the menu bar and the app menu ask for. */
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
  else if (text === "engine:stop") stop();
  else if (verb === "find") view.find?.();
  else if (verb === "refresh") view.refresh?.();
  else if (verb === "sidebar") toggleSidebar();
}

function toggleSidebar() {
  document.body.classList.toggle("no-sidebar");
  remember();
}

// The sidebar and its footer.
const title = el("strong", {}), detail = el("span", {}), dot = el("span.dot", {}), control = el("span", {});
sidebar.append(
  el("div.bar", { "data-tauri-drag-region": "deep" }, round("Hide Sidebar", "panel-left", toggleSidebar)),
  el("div.sections", { "data-tauri-drag-region": true }, sections.map(([name, list]) => el("section", {}, el("h2", {}, name),
    list.map((p) => el("button", { type: "button", "data-page": p.id, onclick: () => app.go(p.id) }, icon(p.icon), p.title))))),
  el("footer", {}, dot, el("div", { role: "status" }, title, detail), control));

function drawEngine() {
  const { state } = app;
  document.body.dataset.engine = state;
  title.textContent = { asleep: "Asleep", starting: "Starting…", running: "Running", stopping: "Stopping…" }[state];
  if (state !== "running") detail.textContent = state === "asleep" ? "No memory in use" : "";
  control.replaceChildren(state === "asleep" ? round("Start Engine", "play", () => power(true))
    : state === "running" ? round("Stop Engine", "power", stop) : spinner());
}

async function readMemory() {
  if (app.state !== "running" || document.hidden) return;
  const status = await invoke("status").catch(() => null);
  if (status && app.state === "running") detail.textContent = `${bytes(status.bytes)} of memory`;
}

function changed(kind) {
  if (!page.kinds?.includes(kind)) return;
  if (document.hidden) {
    stale = true;
    return;
  }
  // One command causes several events. The list is read once they have settled.
  clearTimeout(soon);
  soon = setTimeout(() => view.refresh(), 120);
}

function setState(state) {
  app.state = state;
  drawEngine();
  readMemory();
  view?.refresh?.();
}

listen("engine", setState);
listen("changed", changed);
listen("menu", command);
document.addEventListener("visibilitychange", () => {
  if (document.hidden) return;
  readMemory();
  if (stale) view.refresh();
  stale = false;
});
// The web view's own menu offers things like "Reload", which mean nothing here.
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input, textarea, .terminal") && !getSelection().toString()) e.preventDefault();
});
setInterval(readMemory, 4000);

app.info = await invoke("ready");
document.body.classList.toggle("no-sidebar", !app.info.sidebar);
app.state = app.info.state;
drawEngine();
show(app.info.page);
view.refresh?.();
readMemory();
if (app.info.action) command(app.info.action);
