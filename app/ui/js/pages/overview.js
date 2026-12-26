import { act, get, invoke } from "../api.js";
import { wide } from "../list.js";
import { tiles, usage } from "../tabs.js";
import { bytes, percent, plural } from "../text.js";
import { el, empty, icon, round, say } from "../ui.js";
import { nameOf } from "./containers.js";

const EVERY = 2000;
const rate = (n) => (n >= 1 ? `${bytes(n)}/s` : "–");
const columns = [
  { id: "name", title: "Name", value: (r) => r.name.toLowerCase() },
  { id: "cpu", title: "CPU", value: (r) => r.cpu, show: percent },
  { id: "memory", title: "Memory", value: (r) => r.memory, show: bytes },
  { id: "network", title: "Network", value: (r) => r.down + r.up, show: rate },
  { id: "disk", title: "Disk", value: (r) => r.read + r.write, show: rate },
];
const KEYS = ["cpu", "memory", "down", "up", "read", "write"];
const add = (rows) => Object.fromEntries(KEYS.map((k) => [k, rows.reduce((n, r) => n + r[k], 0)]));

/** Belongs together: a compose project, or the cluster. */
function group(c) {
  const l = c.Labels;
  if ("io.kubernetes.pod.namespace" in l || "dev.coble.kubernetes" in l) return "Kubernetes";
  return l["com.docker.compose.project"] ?? null;
}

export const activity = {
  id: "activity", title: "Activity Monitor", icon: "activity",
  mount(main, app) {
    const total = tiles(), closed = new Set();
    let sort = { id: "cpu", down: true }, rows = [], before = new Map(), engine = null, timer = 0, open = true;

    const heads = columns.map((c) => el("th", { scope: "col" }, el("button", {
      type: "button",
      onclick: () => { sort = { id: c.id, down: sort.id === c.id ? !sort.down : c.id !== "name" }; draw(); },
    }, c.title, icon("chevron-down"))));
    const body = el("tbody");
    const table = el("div.table", {}, el("table", {}, el("thead", {}, el("tr", {}, heads, el("th", {}, el("span.unseen", {}, "Actions")))), body));
    const note = el("div.note", { hidden: true });
    const { sub } = wide(this.title, main, table, note, el("div.tiles.row", {}, Object.values(total).map((t) => t.node)));

    const visit = (r) => app.go(r.machine ? "machines" : "containers", r.key);
    const line = (r, level) => el("tr", {
      "aria-level": level, "data-key": r.key, className: level > 1 ? "child" : "",
      ondblclick: () => (r.children ? flip(r) : visit(r)),
    },
    columns.map((c, i) => (i ? el("td", {}, c.show(c.value(r))) : el("td", {}, el("span.file", {},
      r.children ? el("button.twist", { type: "button", "aria-expanded": String(!closed.has(r.key)), "aria-label": `Containers of ${r.name}`, onclick: () => flip(r) }, icon("chevron-right")) : el("span.twist"),
      icon(r.children ? "layers" : r.machine ? "monitor" : "box", "accent"), r.children ? el("span", { title: r.name }, r.name)
        : el("button.plain", { type: "button", title: `Show ${r.name}`, onclick: () => visit(r) }, r.name))))),
    el("td", {}, r.children ? null : round(`Stop ${r.name}`, "square", () => act("POST", `/containers/${r.key}/stop`).catch((e) => say(e, { bad: true })))));

    const flip = (r) => { if (!closed.delete(r.key)) closed.add(r.key); draw(); };

    const draw = () => {
      const column = columns.find((c) => c.id === sort.id);
      const order = (list) => list.toSorted((a, b) => {
        const [x, y] = [column.value(a), column.value(b)];
        return (x < y ? -1 : x > y ? 1 : 0) * (sort.down ? -1 : 1) || a.name.localeCompare(b.name);
      });
      heads.forEach((h, i) => { h.ariaSort = columns[i].id === sort.id ? (sort.down ? "descending" : "ascending") : "none"; });
      const focus = document.activeElement?.closest?.("tbody tr")?.dataset.key;
      const which = document.activeElement?.className;
      body.replaceChildren(...order(rows).flatMap((r) => [line(r, 1), ...(r.children && !closed.has(r.key) ? order(r.children).map((c) => line(c, 2)) : [])]));
      if (focus) [...body.children].find((n) => n.dataset.key === focus)?.querySelector(`button.${which}`)?.focus();
    };

    const message = (node) => {
      note.replaceChildren(...(node ? [node] : []));
      note.hidden = !node;
      table.hidden = !!node;
    };

    const sample = async () => {
      const list = await get("/containers/json");
      const now = await Promise.all(list.map((c) => get(`/containers/${c.Id}/stats?stream=false&one-shot=true`).catch(() => null)));
      const status = await invoke("status");
      if (!open) return;
      const old = before, groups = new Map();
      before = new Map();
      rows = [];
      list.forEach((c, i) => {
        if (!now[i]?.read) return; // stopped in between
        before.set(c.Id, now[i]);
        const pod = c.Labels["io.kubernetes.pod.name"];
        if (c.Labels["io.kubernetes.docker.type"] === "podsandbox") return;
        const row = { ...usage(now[i], old.get(c.Id)), key: c.Id, name: pod ?? nameOf(c), machine: "dev.coble.machine" in c.Labels };
        const g = group(c);
        if (g) groups.set(g, [...(groups.get(g) ?? []), row]);
        else rows.push(row);
      });
      for (const [name, children] of groups) rows.push({ key: `group:${name}`, name, children, ...add(children) });
      sub.textContent = plural(list.length, "container");
      message(list.length ? null : empty("activity", "Nothing is running", "Containers and machines appear here while they run."));
      draw();

      const all = add(rows);
      const at = performance.now(), cpu = engine && status ? ((status.cpu - engine.cpu) / (at - engine.at)) * 1e5 : null;
      engine = status && { cpu: status.cpu, at };
      if (!old.size && list.length) return; // rates need two samples
      total.cpu.push(all.cpu, cpu === null ? "" : `${percent(cpu)} for the whole engine`);
      total.memory.push(all.memory, status ? `${bytes(status.bytes)} for the whole engine` : "");
      total.network.push(all.down + all.up, `${bytes(all.down)}/s in, ${bytes(all.up)}/s out`);
      total.disk.push(all.read + all.write, `${bytes(all.read)}/s read, ${bytes(all.write)}/s written`);
    };

    // Counters are only read while somebody can see them.
    const tick = async () => {
      clearTimeout(timer);
      if (!open) return;
      if (app.state !== "running") {
        [rows, before, engine, sub.textContent] = [[], new Map(), null, ""];
        return message(app.asleep());
      }
      if (!document.hidden) {
        await sample().catch((e) => e !== "asleep" && message(empty("triangle-alert", "This did not work", String(e?.message ?? e))));
      }
      if (open) timer = setTimeout(tick, before.size && !total.cpu.node.dataset.warm ? 700 : EVERY);
      total.cpu.node.dataset.warm = "1";
    };
    document.addEventListener("visibilitychange", tick);
    return {
      refresh: tick,
      close() { open = false; clearTimeout(timer); document.removeEventListener("visibilitychange", tick); },
    };
  },
};
