// The page most sections share: a list on the left, details with tabs on the right.
import { button, el, empty, failure, icon, menu, round, say, sign, spinner } from "./ui.js";

/** What each page showed last. Survives changing pages. */
const memory = {};

/**
 * A page is { id, title, icon, kinds, load(options), subtitle(groups), tabs(row), nothing, add,
 *             sorts, options, more, head, hint }.
 * `load` resolves to groups { title, rows }; a row is { key, name, title, detail, links, sign, tone,
 * badge, state, data, children, actions(view), buttons(view), menu(view), remove(view) }.
 * `detail` and `links` stand below the name in the list, `state` and `buttons` in the header.
 */
export class ListPage {
  #page; #app; #at; #groups = null; #problem = null; #busy = new Set(); #turn = 0; #drawn = ""; #top = ""; #shown = null; #closed = false; #last = null; #asked = false;

  constructor(page, main, app) {
    this.#page = page;
    this.#app = app;
    this.#at = memory[page.id] ??= {
      key: null, tab: null, query: "", sort: page.sorts?.[0].id, closed: new Set(),
      options: Object.fromEntries((page.options ?? []).map((o) => [o.id, o.value])),
    };
    this.count = el("p");
    this.pill = page.sorts && el("button.pill", { type: "button", "aria-haspopup": "menu", onclick: () => this.#sortMenu() });
    this.search = el("input.search", {
      type: "search", placeholder: `Search ${page.title.toLowerCase()}`, "aria-label": `Search ${page.title.toLowerCase()}`,
      value: this.#at.query, hidden: !this.#at.query, spellcheck: false, autocorrect: "off",
      oninput: () => { this.#at.query = this.search.value; this.#draw(); },
      onkeydown: (e) => {
        if (e.key === "Escape") this.#endSearch();
        else if (e.key === "ArrowDown") this.#focusRow();
        else return;
        e.preventDefault();
      },
    });
    this.tree = el("div.rows", { role: "treegrid", "aria-label": page.title, onkeydown: (e) => this.#keys(e) });
    this.note = el("div.note", {});
    this.top = el("header.top", { "data-tauri-drag-region": "deep" });
    this.tabs = el("div.tabs", { role: "tablist", "aria-label": "Details", onkeydown: (e) => this.#tabKeys(e) });
    this.body = el("div.body", { role: "tabpanel" });
    main.replaceChildren(
      el("section.list", { "aria-label": page.title },
        el("header.bar", { "data-tauri-drag-region": "deep" },
          el("div.title", {}, el("h1", {}, page.title), this.count),
          this.pill,
          round("Search", "search", () => this.find()),
          page.add ? round(page.add.label, "plus", () => page.add.run(this)) : page.head?.(this)),
        this.search, this.tree, this.note),
      el("section.detail", { "aria-label": "Details" }, this.top, this.tabs, this.body));
    this.#draw();
  }

  get app() { return this.#app; }
  get options() { return this.#at.options; }
  get groups() { return this.#groups ?? []; }

  close() {
    this.#closed = true;
    this.#turn++;
    this.#shown?.view?.close?.();
    this.#page.close?.();
  }

  async refresh() {
    if (this.#closed) return; // an action finished after the person went to another page
    const turn = ++this.#turn;
    if (this.#page.kinds && this.#app.state !== "running") {
      this.#groups = this.#problem = null;
      this.#draw();
      return;
    }
    try {
      const groups = await this.#page.load(this.#at.options, this);
      if (turn !== this.#turn) return;
      [this.#groups, this.#problem] = [groups, null];
    } catch (error) {
      if (turn !== this.#turn) return;
      // The engine went to sleep while it was being asked. Its own event redraws the page.
      if (error === "asleep") return;
      this.#problem = error;
    }
    this.#draw();
  }

  /** Runs an action while its row shows that something is going on. */
  async work(key, action) {
    if (this.#busy.has(key)) return;
    this.#busy.add(key);
    this.#draw();
    try {
      await action();
    } catch (error) {
      say(error, { bad: true });
    }
    this.#busy.delete(key);
    await this.refresh();
    this.#draw();
  }

  /** Goes to a row, which may only appear after the next refresh. */
  select(key, tab) {
    if (tab) this.#at.tab = tab;
    this.#at.key = key;
    this.#asked = true;
    this.#draw();
    this.tree.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest" });
  }

  /** Does what a row has under this label, as a button or in its menu. */
  choose(key, label) {
    const row = this.#all().find((r) => r.key === key);
    [...(row?.buttons?.(this) ?? []), ...(row?.menu?.(this) ?? [])].find((i) => i && i.label === label)?.run();
  }

  find() {
    this.search.hidden = false;
    this.search.select();
  }

  add() { this.#page.add?.run(this); }

  #endSearch() {
    this.search.value = this.#at.query = "";
    this.search.hidden = true;
    this.#draw();
    this.#focusRow();
  }

  #all(rows = this.groups.flatMap((g) => g.rows)) {
    return rows.flatMap((r) => [r, ...this.#all(r.children ?? [])]);
  }

  #sorted(rows) {
    const { compare } = this.#page.sorts?.find((s) => s.id === this.#at.sort) ?? {};
    const query = this.#at.query.trim().toLowerCase();
    const hit = (r) => `${r.name} ${r.detail ?? ""} ${(r.links ?? []).map((l) => l.label).join(" ")}`.toLowerCase().includes(query);
    const list = rows.flatMap((r) => {
      if (!query || hit(r)) return [r];
      const children = r.children?.filter(hit);
      return children?.length ? [{ ...r, children }] : [];
    });
    return compare ? list.sort(compare) : list;
  }

  /** Something is always selected, so the details are never empty. What was deleted hands over to its neighbour. */
  #settle(groups) {
    const at = this.#at, last = this.#last, rows = this.#all(groups.flatMap((g) => g.rows)), i = rows.findIndex((r) => r.key === at.key);
    if (i >= 0) this.#last = { key: at.key, i };
    // What was asked for by its key may still have to appear.
    else if (rows.length && (last?.key === at.key || !(this.#asked || this.#page.hint?.(this)))) {
      at.key = rows[Math.min(last?.i ?? 0, rows.length - 1)].key;
      this.#settle(groups);
    }
  }

  #draw() {
    if (this.#closed) return;
    const { state } = this.#app;
    const page = this.#page, at = this.#at;
    this.count.textContent = this.#groups ? page.subtitle?.(this.#groups, this) ?? "" : "";
    if (this.pill) {
      this.pill.replaceChildren(page.sorts.find((s) => s.id === at.sort).label, icon("chevron-down"));
      this.pill.ariaLabel = `Sort and filter, now by ${this.pill.textContent}`;
    }

    const groups = this.groups.map((g) => ({ ...g, rows: this.#sorted(g.rows) })).filter((g) => g.rows.length);
    if (!at.query) this.#settle(groups);
    // Most events change nothing that is visible. Then hover and focus stay undisturbed.
    const drawn = JSON.stringify([groups, at.key, [...at.closed], [...this.#busy]]);
    if (drawn !== this.#drawn) {
      this.#drawn = drawn;
      const focus = this.tree.contains(document.activeElement) && document.activeElement;
      const kept = focus && [focus.closest(".row").dataset.key, focus.dataset.action];
      this.tree.replaceChildren(...groups.flatMap((g) => [
        g.title && el("div.heading", { role: "presentation" }, el("h2", {}, g.title), el("span", {}, String(g.rows.length))),
        ...g.rows.flatMap((r) => this.#row(r, 1)),
      ].filter(Boolean)));
      const rows = this.#nodes();
      (rows.find((n) => n.ariaSelected === "true") ?? rows[0])?.setAttribute("tabindex", "0");
      if (kept) {
        const row = rows.find((n) => n.dataset.key === kept[0]);
        (row?.querySelector(`[data-action="${kept[1]}"]`) ?? row ?? rows[0])?.focus();
      }
    }

    let note = null;
    if (page.kinds && state !== "running") note = this.#app.asleep();
    else if (this.#problem) note = failure(this.#problem, () => this.refresh());
    else if (!this.#groups) note = el("div.empty.late", {}, spinner("Loading"));
    else if (!groups.length) {
      note = at.query ? empty("search", "Nothing found", `No match for “${at.query.trim()}”`) : page.nothing?.(this);
    }
    // Without anything to list there are no details either, and what there is to say gets all the room.
    const alone = !!note && !at.query;
    this.note.parentNode.parentNode?.classList.toggle("alone", alone);
    if (this.note.dataset.of !== note?.textContent) this.note.replaceChildren(...(note ? [note] : []));
    this.note.dataset.of = note?.textContent ?? "";
    this.note.hidden = !note;
    this.tree.hidden = !!note;
    this.#detail();
  }

  #row(row, level) {
    const { key } = row;
    const closed = this.#at.closed.has(key) && !this.#at.query;
    const busy = this.#busy.has(key);
    const node = el("div.row", {
      role: "row", tabIndex: -1, "aria-level": level, "aria-selected": String(key === this.#at.key),
      "aria-expanded": row.children ? String(!closed) : null, "data-key": key,
      onclick: (e) => {
        if (e.target.closest("button")) return;
        this.select(key);
        this.#focusRow(key);
        if (e.target.closest(".twist") && row.children) this.#toggle(key);
      },
      ondblclick: (e) => row.children && !e.target.closest("button, .twist") && this.#toggle(key),
      oncontextmenu: (e) => {
        e.preventDefault();
        const items = row.menu?.(this);
        if (items) menu({ x: e.clientX, y: e.clientY }, items);
      },
    },
    el("span.twist", {}, row.children && icon("chevron-right")),
    sign({ ...row.sign, tone: row.tone }),
    el("span.names", { role: "gridcell" },
      el("span.name", { title: row.name }, row.title ?? row.name),
      (row.detail || row.links?.length) && el("span.sub", {},
        row.detail && el("span", { title: row.detail }, row.detail),
        row.links?.map((l) => el("button.port", { type: "button", title: l.why, "aria-label": l.why, onclick: l.run, tabIndex: -1 }, l.label)))),
    row.badge && el("span.badge", { role: "gridcell" }, row.badge),
    el(`span.actions${busy ? ".busy" : ""}`, { role: "gridcell" },
      busy ? spinner() : (row.actions?.(this) ?? []).map((a) => round(a.label, a.icon, () => a.run(), {
        "data-action": a.icon, disabled: a.disabled, title: a.why ?? a.label, tabIndex: -1,
      })),
      row.menu && round("More", "ellipsis", (e) => menu(e.currentTarget, row.menu(this)), { "data-action": "more", "aria-haspopup": "menu", tabIndex: -1 })));
    node.row = row;
    return [node, ...(row.children && !closed ? this.#sorted(row.children).flatMap((c) => this.#row(c, level + 1)) : [])];
  }

  #toggle(key) {
    if (!this.#at.closed.delete(key)) this.#at.closed.add(key);
    this.#draw();
  }

  #nodes() { return [...this.tree.querySelectorAll(".row")]; }

  #focusRow(key = this.#at.key) {
    const nodes = this.#nodes();
    (nodes.find((n) => n.dataset.key === key) ?? nodes[0])?.focus();
  }

  #keys(e) {
    const node = e.target.closest(".row");
    if (!node || e.metaKey || e.ctrlKey || e.altKey) return;
    const { row } = node, nodes = this.#nodes(), i = nodes.indexOf(node);
    const buttons = [...node.querySelectorAll("button:enabled")], b = buttons.indexOf(document.activeElement);
    const go = (n) => { if (n) { this.select(n.dataset.key); this.#focusRow(n.dataset.key); } };
    const expanded = node.ariaExpanded;
    switch (e.key) {
      case "ArrowDown": go(nodes[i + 1]); break;
      case "ArrowUp": go(nodes[i - 1]); break;
      case "Home": go(nodes[0]); break;
      case "End": go(nodes.at(-1)); break;
      case "ArrowRight":
        if (b < 0 && expanded === "false") this.#toggle(row.key);
        else buttons[b + 1]?.focus();
        break;
      case "ArrowLeft":
        if (b > 0) buttons[b - 1].focus();
        else if (b === 0) node.focus();
        else if (expanded === "true") this.#toggle(row.key);
        else go(nodes.slice(0, i).findLast((n) => n.ariaLevel < node.ariaLevel));
        break;
      case "Backspace": case "Delete": row.remove?.(this); break;
      case "Enter": case " ":
        if (b >= 0) return; // the button itself reacts
        go(node);
        break;
      default: return;
    }
    e.preventDefault();
  }

  #sortMenu() {
    const at = this.#at, page = this.#page;
    menu(this.pill, [
      ...page.sorts.map((s) => ({ label: s.label, checked: s.id === at.sort, run: () => { at.sort = s.id; this.#drawn = ""; this.#draw(); } })),
      ...(page.options ? [null, ...page.options.map((o) => ({
        label: o.label, checked: at.options[o.id], run: () => { at.options[o.id] = !at.options[o.id]; this.refresh(); },
      }))] : []),
      ...(page.more ? [null, ...page.more(this)] : []),
    ]);
  }

  /** Name, state and buttons of what is selected. They stay while the tabs change. */
  #head(row) {
    const busy = row && this.#busy.has(row.key), buttons = row?.buttons?.(this).filter(Boolean) ?? [];
    const top = JSON.stringify([row, busy, buttons]);
    if (top === this.#top) return;
    this.#top = top;
    const at = this.top.contains(document.activeElement) && document.activeElement.textContent;
    this.top.replaceChildren(...(row ? [
      sign({ ...row.sign, tone: row.tone }, true),
      el("div.names", {}, el("h2", { title: row.name }, row.title ?? row.name), el("p", {}, row.state ?? row.detail)),
      el("div.buttons", {}, busy && spinner(),
        buttons.map((b) => button(b.label, b.run, { icon: b.icon, kind: b.kind, disabled: busy || b.disabled, title: b.why ?? b.label })),
        row.menu && round("More", "ellipsis", (e) => menu(e.currentTarget, row.menu(this)), { "aria-haspopup": "menu" })),
    ] : []));
    if (at !== false) [...this.top.querySelectorAll("button")].find((b) => b.textContent === at)?.focus();
  }

  #detail() {
    const row = this.#all().find((r) => r.key === this.#at.key);
    this.#head(row);
    const tabs = row ? this.#page.tabs(row) : [];
    const tab = tabs.find((t) => t.id === this.#at.tab) ?? tabs[0];
    const names = `${tabs.map((t) => t.id)}/${tab?.id}`;
    if (this.tabs.dataset.names !== names) { // or every event would take the focus away
      this.tabs.dataset.names = names;
      this.tabs.hidden = tabs.length < 2;
      this.tabs.replaceChildren(...(tabs.length > 1 ? tabs : []).map((t) => el("button", {
        type: "button", role: "tab", "aria-selected": String(t === tab), tabIndex: t === tab ? 0 : -1,
        onclick: () => { this.#at.tab = t.id; this.#detail(); },
      }, t.title)));
    }
    const id = row ? `${row.key}\n${tab.id}\n${tab.needs?.(row) ?? ""}` : "";
    if (this.#shown?.id === id) {
      if (row) this.#shown.view?.update?.(row);
      return;
    }
    this.#shown?.view?.close?.();
    this.body.replaceChildren();
    this.body.ariaLabel = tab?.title ?? "Details";
    if (row) this.#shown = { id, view: tab.show(this.body, row, this) };
    else {
      this.#shown = { id };
      const none = this.#page.kinds && this.#app.state !== "running" ? null : this.#page.hint?.(this);
      if (none) this.body.append(none);
    }
  }

  #tabKeys(e) {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
    if (!step) return;
    const all = [...this.tabs.children];
    const next = (all.indexOf(document.activeElement) + step + all.length) % all.length;
    all[next].click();
    this.tabs.children[next].focus();
    e.preventDefault();
  }
}

/** For pages that fill the window. */
export const wide = (title, main, ...children) => {
  const sub = el("p"), end = el("div.bar-end");
  main.classList.remove("alone");
  main.replaceChildren(el("section.wide", { "aria-label": title },
    el("header.bar", { "data-tauri-drag-region": "deep" }, el("div.title", {}, el("h1", {}, title), sub), end),
    ...children));
  return { sub, end };
};

export const byName = (a, b) => a.name.localeCompare(b.name, undefined, { numeric: true });

/** Deletes what a question has listed, except what went away or came into use since it was asked. */
export async function removeUnused(page, asked, erase) {
  const unused = new Set(page.groups.find((g) => g.title === "Unused")?.rows.map((r) => r.key));
  let failed = null;
  // One at a time: the engine fails to delete an image while another one disappears.
  for (const r of asked) if (unused.has(r.key)) await erase(r).catch((e) => { failed ??= e; });
  await page.refresh();
  if (failed) throw failed;
}
