// Tabs that several kinds of things share. `show(body, row, page)` returns { update(row), close() }.
import { jsonLines, query, stream } from "./api.js";
import { button, copy, el, empty, failure, icon, round, Tile } from "./ui.js";
import { ansi, bytes, percent } from "./text.js";

/** @param load async (row, page) => nodes */
export const info = (load) => ({
  id: "info", title: "Info",
  show(body, row, page) {
    const box = el("div.info", {});
    body.append(box);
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
    return { update, close: () => { turn++; } };
  },
});

export const head = ({ picture, tone, name, state, actions = [] }) =>
  el("header.head", {},
    el(`span.picture.big${tone ? `.${tone}` : ""}`, {}, icon(picture)),
    el("div", {}, el("h2", {}, name), state && el("p", {}, state)),
    el("div.buttons", {}, actions));

const pairs = (list) => el("dl", {}, list
  .map(([name, value]) => [name, [value].flat().filter((v) => v != null && v !== false && v !== "")])
  .filter(([, values]) => values.length)
  .map(([name, values]) => el("div", {}, el("dt", {}, name), values.map((v) => el("dd", {}, v)))));

/** @param list [name, value | values] pairs; pairs without a value are left out */
export const card = (title, list) => {
  const body = pairs(list);
  return body.children.length ? el("section.card", {}, title && el("h3", {}, title), body) : null;
};

/** Long lists stay closed. Environment variables often hold secrets. */
export const fold = (title, list) => list.length ? el("details.card", { "data-name": title },
  el("summary", {}, icon("chevron-right"), title, el("span", {}, String(list.length))), pairs(list)) : null;

const MOST = 5000;

/** Shows text that keeps coming. */
export class LogView {
  #lines; #waiting = []; #rest = new Map(); #frame = 0; #timer = 0; #follow = true; #filter = ""; #jump; #style = new Map();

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
        for (const line of this.#lines.children) this.#sift(line);
        this.#scroll();
      },
    });
    body.append(el("div.log", {},
      el("div.tools", {}, filter, tools,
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
    this.#scroll();
  }

  #sift(line) { line.hidden = !!this.#filter && !line.textContent.toLowerCase().includes(this.#filter); }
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

/** @param id row => container id, or null when it is not running */
export const stats = (id) => ({
  id: "stats", title: "Stats", needs: id,
  show(body, row) {
    const container = id(row);
    if (!container) {
      body.append(empty("activity", "Not running", "Numbers appear here while it runs."));
      return;
    }
    const t = tiles();
    body.append(el("div.tiles", {}, Object.values(t).map((tile) => tile.node)));
    let before = null;
    const stop = stream("GET", `/containers/${container}/stats?stream=1`, {
      out: jsonLines((now) => {
        if (before) {
          const u = usage(now, before);
          t.cpu.push(u.cpu, `100 % is one of ${u.cores} cores`);
          t.memory.push(u.memory, `${u.processes} ${u.processes === 1 ? "process" : "processes"}`);
          t.network.push(u.down + u.up, `${bytes(u.totals.down)} received, ${bytes(u.totals.up)} sent`);
          t.disk.push(u.read + u.write, `${bytes(u.totals.read)} read, ${bytes(u.totals.write)} written`);
        }
        before = now;
      }),
    });
    return { close: stop };
  },
});
