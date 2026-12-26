// What runs, what it needs and what it keeps, on one page.
import { act, filters, get, invoke } from "../api.js";
import { wide } from "../list.js";
import { card, counters, repeat, tiles, usage } from "../tabs.js";
import { both, bytes, percent, plural } from "../text.js";
import { button, dialog, el, failure, icon, menu, meter, round, say, sign, spinner } from "../ui.js";
import { containers, newContainer } from "./containers.js";
import { machines } from "./machines.js";

const rate = (n) => (n >= 1 ? `${bytes(n)}/s` : "–");
const columns = [
  { id: "name", title: "Name", value: (u, r) => (r.title ?? r.name).toLowerCase() },
  { id: "cpu", title: "CPU", value: (u) => u.cpu, show: percent, share: (u, most) => u.cpu / (most.cpus * 100) },
  { id: "memory", title: "Memory", value: (u) => u.memory, show: bytes, share: (u, most) => u.memory / most.memory },
  { id: "network", title: "Network", value: (u) => u.down + u.up, show: rate },
];
const NONE = { cpu: 0, memory: 0, down: 0, up: 0, read: 0, write: 0 };
const sum = (list) => Object.fromEntries(Object.keys(NONE).map((k) => [k, list.reduce((n, u) => n + u[k], 0)]));

/** Good first containers. The form still asks before anything happens. */
const starters = [
  ["nginx", "A web server", { image: "nginx:alpine", ports: "8080:80" }],
  ["PostgreSQL", "A database that keeps its data", { image: "postgres:18-alpine", ports: "5432:5432", env: "POSTGRES_PASSWORD=secret", mounts: "postgres:/var/lib/postgresql" }],
  ["Valkey", "A fast store for keys and values", { image: "valkey/valkey:9-alpine", ports: "6379:6379" }],
];

const kept = [["Images", "ImageUsage", "images"], ["Volumes", "VolumeUsage", "volumes"], ["Containers", "ContainerUsage", "containers"], ["Build cache", "BuildCacheUsage", "builds"]];

export const overview = {
  id: "overview", title: "Overview", icon: "layout-dashboard", kinds: ["container", "image", "volume"],
  mount(main, app) {
    const total = tiles(), closed = new Set(), busy = new Set();
    let sort = { id: "memory", down: true }, rows = [], use = new Map(), before = new Map(), engine = null, measured = 0, dirty = true;
    const most = () => app.limits ?? { cpus: 1, memory: 1 };

    const heads = columns.map((c) => el("th", { scope: "col" }, el("button", {
      type: "button",
      onclick: () => { sort = { id: c.id, down: sort.id === c.id ? !sort.down : c.id !== "name" }; draw(); },
    }, c.title, icon("chevron-down"))));
    const body = el("tbody");
    const table = el("section.panel.running", {}, el("table", {},
      el("thead", {}, el("tr", {}, heads, el("th", {}, el("span.unseen", {}, "Actions")))), body));
    const start = el("section.starters", {}, el("h2", {}, "Nothing is running. Start something:"),
      el("div", {}, starters.map(([name, text, preset]) => el("button.starter", { type: "button", onclick: () => newContainer(self, preset) },
        sign({ flags: [preset.image] }, true), el("strong", {}, name), el("span", {}, text)))));
    const disk = el("section.card.disk", {}), facts = el("div", {});
    const note = el("div.note", { hidden: true });
    const page = el("div.overview", {},
      el("div.tiles", {}, Object.values(total).map((t) => t.node)), el("div.columns", {}, el("div", {}, table, start), el("aside", {}, disk, facts)));
    const { sub, end } = wide(this.title, main, page, note);
    end.append(button("New", (e) => menu(e.currentTarget, [
      ["New Container…", "box", "containers"], ["Pull Image…", "package", "images"], ["New Machine…", "monitor", "machines"],
      ["New Volume…", "hard-drive", "volumes"], ["New Network…", "network", "networks"],
    ].map(([label, picture, what]) => ({ label, icon: picture, run: () => app.command(`new:${what}`) }))), { icon: "plus", kind: "primary", "aria-haspopup": "menu" }));

    const visit = (r) => app.go(r.on ?? "containers", r.key);
    const flip = (r) => { if (!closed.delete(r.key)) closed.add(r.key); draw(); };

    // What the rows need from the page they come from.
    const self = {
      app, refresh: () => poll.now(),
      async work(key, action) {
        busy.add(key);
        draw();
        await action().catch((e) => say(e, { bad: true }));
        busy.delete(key);
        await poll.now();
        draw();
      },
    };

    /** The rows on the screen by key. They stay, so a click never hits something that was just replaced. */
    const lines = new Map();
    const line = (r, level) => {
      const look = JSON.stringify([r, level, closed.has(r.key), busy.has(r.key)]), used = use.get(r.key) ?? NONE;
      let l = lines.get(r.key);
      if (l?.look !== look) {
        const cells = columns.slice(1).map((c) => el("td", {}, el("span", {}), c.share && meter(0)));
        l = {
          look, cells,
          node: el("tr", { "aria-level": level, "data-key": r.key, ondblclick: (e) => !e.target.closest("button") && (r.children ? flip(r) : visit(r)) },
            el("td", {}, el("div.who", {},
              r.children ? el("button.twist", { type: "button", "aria-expanded": String(!closed.has(r.key)), "aria-label": `Containers of ${r.name}`, onclick: () => flip(r) }, icon("chevron-right")) : el("span.twist"),
              sign({ ...r.sign, tone: r.tone }),
              el("div.names", {}, el("button.name", { type: "button", title: `Show ${r.name}`, onclick: () => visit(r) }, r.title ?? r.name),
                el("span.sub", {}, el("span", {}, r.detail), r.links?.map((k) => el("button.port", { type: "button", title: k.why, "aria-label": k.why, onclick: k.run }, k.label)))))),
            cells,
            el("td", {}, busy.has(r.key) ? spinner() : r.actions?.(self).map((a) => round(a.label, a.icon, a.run)))),
        };
        lines.set(r.key, l);
      }
      columns.slice(1).forEach((c, i) => {
        l.cells[i].firstChild.textContent = c.show(c.value(used));
        if (c.share) l.cells[i].lastChild.firstChild.style.width = `${Math.min(100, c.share(used, most()) * 100).toFixed(1)}%`;
      });
      return l.node;
    };

    const draw = () => {
      const column = columns.find((c) => c.id === sort.id);
      const order = (list) => list.toSorted((a, b) => {
        const [x, y] = [a, b].map((r) => column.value(use.get(r.key) ?? NONE, r));
        return (x < y ? -1 : x > y ? 1 : 0) * (sort.down ? -1 : 1) || a.name.localeCompare(b.name);
      });
      heads.forEach((h, i) => { h.ariaSort = columns[i].id === sort.id ? (sort.down ? "descending" : "ascending") : "none"; });
      const next = order(rows).flatMap((r) => [line(r, 1), ...(r.children && !closed.has(r.key) ? order(r.children).map((c) => line(c, 2)) : [])]);
      if (next.length !== body.children.length || next.some((n, i) => n !== body.children[i])) {
        const focus = body.contains(document.activeElement) && document.activeElement, row = focus && focus.closest("tr");
        const at = row && [...row.querySelectorAll("button")].indexOf(focus);
        body.replaceChildren(...next);
        if (row) lines.get(row.dataset.key)?.node.querySelectorAll("button")[at]?.focus();
      }
      for (const [key, l] of lines) if (!l.node.isConnected) lines.delete(key);
      table.hidden = !rows.length;
      start.hidden = !!rows.length;
    };

    /** @param node a message instead of everything else */
    const message = (node) => {
      if (note.textContent !== (node?.textContent ?? "")) note.replaceChildren(...(node ? [node] : []));
      note.hidden = !node;
      page.hidden = !!node;
      end.hidden = !!node;
    };

    // Adding up every volume makes the engine read a lot, so it is asked only after changes, and not often.
    const measure = async () => {
      [dirty, measured] = [false, Date.now()];
      const df = await get("/system/df"), parts = kept.map(([name, key, to]) => ({ name, to, size: df[key]?.TotalSize ?? 0, count: df[key]?.TotalCount ?? 0 }));
      const all = parts.reduce((n, p) => n + p.size, 0);
      disk.replaceChildren(
        el("h3", {}, "Disk", el("span", {}, bytes(all))),
        el("div.share", { "aria-hidden": "true" }, parts.map((p, i) => p.size > 0 && el(`i.d${i + 1}`, { style: `flex-grow: ${p.size / all}` }))),
        ...parts.map((p, i) => el("button.part", { type: "button", onclick: () => app.go(p.to) }, el(`i.d${i + 1}`), el("span", {}, p.name), el("span", {}, String(p.count)), el("strong", {}, bytes(p.size)))),
        button("Free Up Space…", () => freeUp(self), { icon: "brush-cleaning" }));
    };

    const sample = async () => {
      const [[{ rows: own }], [{ rows: systems }]] = await Promise.all([containers.load({ stopped: false }), machines.load(null, self)]);
      const list = [...own, ...systems.filter((r) => r.tone).map((r) => ({ ...r, on: "machines" }))], alone = list.flatMap((r) => r.children ?? [r]);
      const [status, ...now] = await Promise.all([invoke("status"), ...alone.map((r) => counters(r.key))]);
      const old = before, used = new Map();
      before = new Map();
      alone.forEach((r, i) => {
        if (!now[i]?.read) return; // stopped in between
        const last = old.get(r.key), soon = last && Date.parse(now[i].read) - Date.parse(last.read) < 600; // too short to tell a speed
        before.set(r.key, soon ? last : now[i]);
        used.set(r.key, soon ? use.get(r.key) : usage(now[i], last));
      });
      for (const r of list) if (r.children) used.set(r.key, sum(r.children.map((c) => used.get(c.key) ?? NONE)));
      [rows, use] = [list, used];
      const on = alone.filter((r) => r.tone), linux = on.filter((r) => r.on).length;
      sub.textContent = on.length ? `${both(on.length - linux, linux)} running` : "";
      message(null);
      draw();
      if (dirty && Date.now() - measured > 15_000) measure().catch(() => {});

      const all = sum(list.map((r) => used.get(r.key) ?? NONE)), at = performance.now();
      const cpu = engine && status ? ((status.cpu - engine.cpu) / (at - engine.at)) * 1e5 : null;
      if (!status || (engine && at - engine.at < 600)) return;
      engine = { cpu: status.cpu, at };
      total.memory.push(status.bytes, `${bytes(all.memory)} in containers`);
      if (cpu === null) return; // speeds need two samples
      total.cpu.push(Math.max(0, cpu), `${percent(all.cpu)} in containers`);
      total.network.push(all.down + all.up, `${bytes(all.down)}/s in, ${bytes(all.up)}/s out`);
      total.disk.push(all.read + all.write, `${bytes(all.read)}/s read, ${bytes(all.write)}/s written`);
    };

    const poll = repeat(async () => {
      if (app.state !== "running") {
        [rows, before, engine, sub.textContent] = [[], new Map(), null, ""];
        return message(app.asleep());
      }
      if (app.facts && !facts.firstChild) {
        const { ServerVersion, KernelVersion, NCPU, MemTotal } = app.facts;
        facts.replaceChildren(card("Engine", [["Docker", ServerVersion], ["Linux", KernelVersion.split("-")[0]], ["Processors", NCPU], ["Memory", `up to ${bytes(MemTotal)}`]]));
        facts.firstChild.append(button("Settings", () => app.go("settings"), { icon: "settings" }));
      }
      await sample().catch((e) => e !== "asleep" && message(failure(e, () => poll.now())));
    });
    return { refresh() { dirty = true; return poll.now(); }, close: poll.stop, free: () => freeUp(self) };
  },
};

/** Machines and the cluster are stopped on purpose, and everything in them would be lost. */
const lasting = ["dev.coble.machine", "dev.coble.kubernetes", "io.kubernetes.pod.namespace"];

/** Asks what can go. At first only the build cache is chosen: it is the one thing that nobody misses. */
async function freeUp(page) {
  const [df, all, { Volumes }] = await Promise.all([get("/system/df"), get("/containers/json?all=1&size=1"), get(`/volumes${filters({ dangling: ["true"] })}`)]);
  const stopped = all.filter((c) => /^(exited|created|dead)$/.test(c.State) && !lasting.some((l) => l in c.Labels));
  const volumes = Volumes ?? [], size = (list, pick) => list.reduce((n, x) => n + Math.max(0, pick(x) ?? 0), 0);
  const measured = new Map((df.VolumeUsage?.Items ?? []).map((v) => [v.Name, v.UsageData?.Size]));
  const names = (list) => (list.length > 8 ? `${list.slice(0, 8).join(", ")} and ${list.length - 8} more.` : `${list.join(", ")}.`);
  const cache = df.BuildCacheUsage?.Reclaimable ?? 0, images = df.ImageUsage?.Reclaimable ?? 0;
  const fields = [
    cache > 0 && { id: "cache", label: `Build cache, ${bytes(cache)}`, value: true, hint: "The next builds take longer once." },
    images > 0 && { id: "images", label: `Unused images, up to ${bytes(images)}`, hint: "Images that you built and did not push are gone for good." },
    stopped.length > 0 && { id: "stopped", label: `${plural(stopped.length, "stopped container")}, ${bytes(size(stopped, (c) => c.SizeRw))}`, hint: names(stopped.map((c) => c.Names[0].slice(1))) },
    volumes.length > 0 && { id: "volumes", label: `${plural(volumes.length, "unused volume")}, ${bytes(size(volumes, (v) => measured.get(v.Name)))}`, hint: `${names(volumes.map((v) => (v.Name.length === 64 ? v.Name.slice(0, 12) : v.Name)))} Their files are deleted for good.` },
  ].filter(Boolean).map((f) => ({ kind: "check", ...f }));
  if (!fields.length) return say("There is nothing to free up");
  dialog({
    title: "Free Up Space", text: "Nothing that runs is touched.", fields, action: "Delete", danger: true,
    async run(v, ui) {
      let freed = 0;
      // One by one and never by force: what came into use since the question is refused, and stays.
      const each = async (what, list, erase) => {
        for (const [i, x] of list.entries()) {
          ui.progress(`Deleting ${what}…`, i / list.length);
          await erase(x).catch(() => {});
        }
      };
      if (v.stopped) await each("containers", stopped, async (c) => { await act("DELETE", `/containers/${c.Id}?v=1`); freed += c.SizeRw ?? 0; });
      ui.progress("Deleting…");
      if (v.images) freed += (await act("POST", `/images/prune${filters({ dangling: ["false"] })}`)).SpaceReclaimed ?? 0;
      if (v.volumes) await each("volumes", volumes, async (x) => { await act("DELETE", `/volumes/${encodeURIComponent(x.Name)}`); freed += Math.max(0, measured.get(x.Name) ?? 0); });
      ui.progress("Deleting…");
      if (v.cache) freed += (await act("POST", "/build/prune?all=1")).SpaceReclaimed ?? 0;
      say(`${bytes(freed)} freed`);
      await page.refresh();
    },
  });
}
