// Tabs that several kinds of things share. `show(body, row, page)` returns { update(row), close() }.
import { get, query, stream } from "./api.js";
import { button, copy, el, failure, icon, round, Tile } from "./ui.js";
import { ansi, bytes, percent, plural } from "./text.js";

/**
 * @param load async (row, page) => nodes
 * @param running row => container id, or null when it is not running. With it there are live numbers on top.
 */
export const info = (load, running) => ({
  id: "info", title: "Info", needs: running,
  show(body, row, page) {
    const id = running?.(row), numbers = id && live(id), box = el("div.info", {});
    body.append(...(numbers ? [numbers.node] : []), box);
    let turn = 0;
    const update = async (row) => {
      const mine = ++turn;
      try {
        const nodes = (await load(row, page)).flat().filter(Boolean);
        if (mine !== turn) return;
        const open = new Set([...box.querySelectorAll("details[open]")].map((d) => d.dataset.name));
        const next = el("div", {}, nodes);
        for (const d of next.querySelectorAll("details")) d.open ||= open.has(d.dataset.name);
        // Most events change nothing here. Then focus and selected text stay as they are.
        if (next.innerHTML !== box.innerHTML) box.replaceChildren(...next.childNodes);
      } catch (error) {
        // Deleted meanwhile: the list is about to say so.
        if (mine === turn && error !== "asleep" && !/no such/i.test(error)) box.replaceChildren(failure(error));
      }
    };
    update(row);
    return { update, close() { turn++; numbers?.stop(); } };
  },
});

const pairs = (list) => el("dl", {}, list
  .map(([name, value]) => [name, [value].flat().filter((v) => v != null && v !== false && v !== "")])
  .filter(([, values]) => values.length)
  .map(([name, values]) => el("div", {}, el("dt", {}, name), values.map((v) => el("dd", {}, v)))));

/** @param list [name, value | values] pairs; pairs without a value are left out */
export const card = (title, list) => {
  const body = pairs(list);
  return body.children.length ? el("section.card", {}, title && el("h3", {}, title), body) : null;
};

/** @param list of `thing`, the ways to other pages */
export const things = (title, list) => (list.length ? el("section.card.things", {}, el("h3", {}, title), list) : null);

/** Long lists stay closed. Environment variables often hold secrets. */
export const fold = (title, list) => list.length ? el("details.card", { "data-name": title },
  el("summary", {}, icon("chevron-right"), title, el("span", {}, String(list.length))), pairs(list)) : null;

const MOST = 5000;
/** Marks what the filter found, without changing the lines. Only one log is visible at a time. */
const HITS = new Highlight();
CSS.highlights.set("hit", HITS);

/** Shows text that keeps coming. */
export class LogView {
  #lines; #waiting = []; #rest = new Map(); #frame = 0; #timer = 0; #follow = true; #filter = ""; #jump; #found; #style = new Map();

  constructor(body, { tools = [], waiting = "Nothing written yet" } = {}) {
    this.#lines = el("div.lines", {
      role: "log", "aria-live": "off", "aria-label": "Output", tabIndex: 0, "data-empty": waiting,
      onscroll: () => {
        const box = this.#lines;
        this.#follow = box.scrollTop + box.clientHeight > box.scrollHeight - 8;
        this.#jump.hidden = this.#follow;
      },
    });
    this.#jump = button("Latest", () => { this.#follow = true; this.#scroll(); }, { icon: "arrow-down-to-line", hidden: true });
    const filter = el("input", {
      type: "search", placeholder: "Filter", "aria-label": "Filter lines", spellcheck: false, autocorrect: "off",
      oninput: () => {
        this.#filter = filter.value.toLowerCase();
        HITS.clear();
        for (const line of this.#lines.children) this.#sift(line);
        this.#tally();
        this.#scroll();
      },
    });
    this.#found = el("span.found", { role: "status" });
    HITS.clear();
    body.append(el("div.log", {},
      el("div.tools", {}, filter, this.#found, tools,
        round("Copy everything", "copy", () => copy(this.text())),
        round("Clear", "ban", () => this.clear())),
      this.#lines, this.#jump));
  }

  text() { return [...this.#lines.children].filter((l) => !l.hidden).map((l) => l.textContent).join("\n"); }

  clear() {
    this.#waiting = [];
    this.#rest.clear();
    this.#lines.replaceChildren();
  }

  /** @param from { name, tone } shown before each line when several sources are mixed */
  write(text, { bad = false, from = null } = {}) {
    const key = `${from?.name}/${bad}`;
    const lines = ((this.#rest.get(key)?.text ?? "") + text).split("\n");
    const rest = lines.pop();
    if (rest) this.#rest.set(key, { text: rest, bad, from });
    else this.#rest.delete(key);
    // Only the newest can be seen, so a flood never builds more than that.
    for (const line of lines.slice(-MOST)) this.#waiting.push({ line, bad, from, key });
    if (this.#waiting.length > MOST) this.#waiting.splice(0, this.#waiting.length - MOST);
    this.#soon();
    // A prompt or a progress bar has no line end. It is shown when nothing follows.
    clearTimeout(this.#timer);
    if (this.#rest.size) this.#timer = setTimeout(() => this.flush(), 400);
  }

  flush() {
    for (const [key, { text, bad, from }] of this.#rest) this.#waiting.push({ line: text, bad, from, key });
    this.#rest.clear();
    this.#soon();
  }

  #soon() { this.#frame ||= requestAnimationFrame(() => { this.#frame = 0; this.#draw(); }); }

  #draw() {
    const page = document.createDocumentFragment();
    for (const { line, bad, from, key } of this.#waiting) {
      if (!this.#style.has(key)) this.#style.set(key, {});
      const node = el(`div${bad ? ".bad" : ""}`, {},
        from && el(`b.from${from.tone}`, {}, `${from.name} `),
        ansi(line, this.#style.get(key)).map((r) => (r.look ? el("span", { className: r.look }, r.text) : r.text)));
      this.#sift(node);
      page.append(node);
    }
    this.#waiting = [];
    this.#lines.append(page);
    for (let extra = this.#lines.children.length - MOST; extra > 0; extra--) this.#lines.firstChild.remove();
    this.#tally();
    this.#scroll();
  }

  #sift(line) {
    line.hidden = !!this.#filter && !line.textContent.toLowerCase().includes(this.#filter);
    if (!this.#filter || line.hidden || HITS.size > 2000) return; // more marks than anybody looks at
    // ponytail: what is found across two colours is not marked, only shown
    const texts = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
    for (let node; (node = texts.nextNode());) {
      const at = node.data.toLowerCase().indexOf(this.#filter);
      if (at < 0) continue;
      const range = new Range();
      range.setStart(node, at);
      range.setEnd(node, at + this.#filter.length);
      HITS.add(range);
    }
  }

  #tally() {
    const n = this.#filter && [...this.#lines.children].filter((l) => !l.hidden).length;
    this.#found.textContent = this.#filter ? plural(n, "line") : "";
  }

  #scroll() { if (this.#follow) this.#lines.scrollTop = this.#lines.scrollHeight; }
}

/** @param sources row => [{ id, running, name? }], several are mixed and named */
export const logs = (sources) => ({
  id: "logs", title: "Logs",
  show(body, row) {
    const live = new Map();
    let times = false;
    const start = (list, since) => {
      const mixed = list.length > 1 || list[0]?.name;
      const order = sources(row).map((s) => s.id); // so a colour stays with its container
      list.forEach(({ id, name }) => {
        const from = mixed ? { name, tone: (order.indexOf(id) % 6) + 1 } : null;
        const path = `/containers/${id}/logs${query({ follow: 1, stdout: 1, stderr: 1, tail: since ? "all" : mixed ? 300 : 2000, timestamps: times ? 1 : 0, since })}`;
        live.set(id, stream("GET", path, {
          out: (text) => view.write(text, { from }),
          err: (text) => view.write(text, { from, bad: true }),
          end: (error) => {
            view.flush();
            live.set(id, null);
            ended.set(id, Date.now() / 1000);
            if (error && error !== "asleep") view.write(`${error}\n`, { bad: true });
          },
        }));
      });
    };
    const ended = new Map();
    const stop = () => { for (const end of live.values()) end?.(); live.clear(); };
    const toggle = el("button.small", {
      type: "button", "aria-pressed": "false",
      onclick: () => {
        times = !times;
        toggle.ariaPressed = String(times);
        stop();
        view.clear();
        start(sources(row));
      },
    }, "Times");
    const view = new LogView(body, { tools: [toggle] });
    start(sources(row));
    return {
      update(next) {
        row = next;
        // It was started again: go on where the last run ended.
        for (const s of sources(row)) {
          if (!live.has(s.id)) start([s]);
          else if (s.running && live.get(s.id) === null) start([s], ended.get(s.id).toFixed(3));
        }
      },
      close: stop,
    };
  },
});

/** What one container uses, from two samples of the engine's counters. */
export function usage(now, before) {
  const sum = (list, pick) => (list ?? []).reduce((n, x) => n + pick(x), 0);
  const totals = (s) => ({
    at: Date.parse(s.read),
    cpu: s.cpu_stats?.cpu_usage?.total_usage ?? 0,
    down: sum(Object.values(s.networks ?? {}), (n) => n.rx_bytes),
    up: sum(Object.values(s.networks ?? {}), (n) => n.tx_bytes),
    read: sum(s.blkio_stats?.io_service_bytes_recursive?.filter((e) => /read/i.test(e.op)), (e) => e.value),
    write: sum(s.blkio_stats?.io_service_bytes_recursive?.filter((e) => /write/i.test(e.op)), (e) => e.value),
  });
  const a = before && totals(before), b = totals(now);
  const seconds = a && (b.at - a.at) / 1000;
  const rate = (k) => (seconds > 0 ? Math.max(0, (b[k] - a[k]) / seconds) : 0);
  const memory = now.memory_stats ?? {};
  return {
    cpu: rate("cpu") / 1e7, // nanoseconds per second, as a percentage of one core
    memory: Math.max(0, (memory.usage ?? 0) - (memory.stats?.inactive_file ?? 0)),
    down: rate("down"), up: rate("up"), read: rate("read"), write: rate("write"),
    processes: now.pids_stats?.current ?? 0, cores: now.cpu_stats?.online_cpus ?? 1, totals: b,
  };
}

export const tiles = () => ({
  cpu: new Tile("CPU", "cpu", percent, 10),
  memory: new Tile("Memory", "memory-stick", bytes, 16e6),
  network: new Tile("Network", "network", (n) => `${bytes(n)}/s`, 1e4),
  disk: new Tile("Disk", "hard-drive", (n) => `${bytes(n)}/s`, 1e5),
});

const EVERY = 2000;

/** Does `work` now and every two seconds, but only while somebody can see the window. Never twice at once. */
export function repeat(work) {
  let timer = 0, open = true, times = 0, going = null, again = false;
  const now = () => {
    again = !!going;
    return going ??= (async () => {
      clearTimeout(timer);
      do {
        again = false;
        if (open && !document.hidden) await work();
      } while (again);
    })().finally(() => {
      going = null;
      if (open && !document.hidden) timer = setTimeout(now, times++ ? EVERY : 700); // speeds need two samples
    });
  };
  document.addEventListener("visibilitychange", now);
  now();
  return { now, stop() { open = false; clearTimeout(timer); document.removeEventListener("visibilitychange", now); } };
}

export const counters = (id) => get(`/containers/${id}/stats?stream=false&one-shot=true`).catch(() => null);

/** What one container uses right now. */
function live(id) {
  const t = tiles();
  let before = null;
  const { stop } = repeat(async () => {
    const now = await counters(id);
    if (!now?.read) return;
    if (before) {
      const u = usage(now, before);
      t.cpu.push(u.cpu, "of one core");
      t.memory.push(u.memory, plural(u.processes, "process", "processes"));
      t.network.push(u.down + u.up, `${bytes(u.totals.down)} in, ${bytes(u.totals.up)} out`);
      t.disk.push(u.read + u.write, `${bytes(u.totals.read)} in, ${bytes(u.totals.write)} out`);
    }
    before = now;
  });
  return { node: el("div.tiles", {}, Object.values(t).map((tile) => tile.node)), stop };
}
