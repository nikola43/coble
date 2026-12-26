// Search over everything in the window: ⌘K, some letters, Return.
import { get } from "./api.js";
import { match } from "./text.js";
import { el, icon, sign } from "./ui.js";

const MOST = 40;

/**
 * An entry is { name, then, sub, where, keys, sign, more, group, run }. `then` is what happens to
 * `name`, and such entries show only once something is typed. `more` is searched, too.
 */
async function things(app, pages) {
  const running = ["containers", "machines"];
  const entry = (page, r, inside) => {
    const name = inside ? r.name : r.title ?? r.name, of = { ...r.sign, tone: r.tone }, more = `${r.name} ${r.detail ?? ""} ${page.title}`;
    // The menu repeats some buttons, and ports in other words.
    const steps = new Map([
      ...page.tabs(r).slice(1).map((t) => [t.title, [t.title, () => app.go(page.id, r.key, t.id)]]),
      ...[...(r.buttons?.(null) ?? []), ...(r.menu?.(null) ?? [])].filter((i) => i && !i.disabled)
        .map((i) => [i.label.match(/:\d+$/)?.[0] ?? i.label, [i.label, () => app.go(page.id, r.key).then(() => app.choose(r.key, i.label))]]),
    ]);
    return [
      { name, sub: r.detail === name ? r.title : r.detail, where: page.title, sign: of, more, group: running.includes(page.id) && r.tone && !r.children && "Running", run: () => app.go(page.id, r.key) },
      ...steps.values().map(([then, run]) => ({ name, then, where: page.title, sign: of, more, run })),
      ...(r.children ?? []).flatMap((c) => entry(page, c, true)),
    ];
  };
  const lists = pages.filter((p) => ["containers", "machines", "images", "networks"].includes(p.id)).map(async (page) => {
    const groups = await page.load({ stopped: true }, { app });
    return groups.flatMap((g) => g.rows).flatMap((r) => entry(page, r));
  });
  // Their page also asks for the sizes, and that takes the engine a while.
  const volumes = get("/volumes").then(({ Volumes }) => (Volumes ?? []).map((v) => ({
    name: v.Name, where: "Volumes", sign: { icon: "hard-drive" }, more: "volume", run: () => app.go("volumes", v.Name),
  })));
  return (await Promise.all([...lists, volumes].map((l) => l.catch(() => [])))).flat();
}

export async function palette(app, pages, commands) {
  if (document.querySelector("dialog[open]")) return;
  const places = pages.map((p) => ({ name: p.title, where: "Page", keys: p.keys, sign: { icon: p.icon }, more: "go to page", group: "Go to", run: () => app.go(p.id) }));
  const orders = commands.map(([name, picture, order, keys, more]) => ({ name, keys, where: "Command", sign: { icon: picture }, more, group: "Do", run: () => app.command(order) }));
  let all = [...orders, ...places], shown = [], at = 0;

  const input = el("input", {
    type: "text", role: "combobox", "aria-expanded": "true", "aria-controls": "found", "aria-autocomplete": "list", "aria-label": "Search everything",
    placeholder: "Search containers, images, pages and actions", spellcheck: false, autocorrect: "off", autocapitalize: "off", autocomplete: "off",
    oninput: () => { at = 0; draw(); },
    onkeydown: (e) => {
      const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
      if (step && shown.length) choose((at + step + shown.length) % shown.length);
      else if (e.key === "Enter") run(shown[at]);
      else return;
      e.preventDefault();
    },
  });
  const list = el("div.found", { id: "found", role: "listbox", "aria-label": "Results" });
  const box = el("dialog.palette", { "aria-label": "Search everything", onclose: () => box.remove(), onclick: (e) => e.target === box && box.close() },
    el("div.ask", {}, icon("search"), input, el("kbd", {}, "esc")), list);

  const run = (entry) => {
    if (!entry) return;
    box.close();
    entry.run();
  };
  const choose = (i) => {
    list.children[0] && list.querySelector("[aria-selected=true]")?.setAttribute("aria-selected", "false");
    at = i;
    const option = document.getElementById(`found-${i}`);
    option?.setAttribute("aria-selected", "true");
    option?.scrollIntoView({ block: "nearest" });
    input.setAttribute("aria-activedescendant", option ? option.id : "");
  };
  const draw = () => {
    const typed = input.value.trim(), order = ["Running", "Do", "Go to"];
    shown = typed
      ? all.map((e) => ({ e, score: match(typed, e.name, `${e.then ?? ""} ${e.more ?? ""}`) })).filter((x) => x.score)
        .map((x) => ({ ...x, score: x.score + (x.e.then ? 0 : 0.5) })).sort((a, b) => b.score - a.score).slice(0, MOST).map((x) => x.e)
      : order.flatMap((g) => all.filter((e) => e.group === g).slice(0, g === "Running" ? 6 : MOST));
    list.replaceChildren(...shown.flatMap((e, i) => [
      !typed && e.group !== shown[i - 1]?.group && el("h2", { role: "presentation" }, e.group),
      el("div.option", { role: "option", id: `found-${i}`, "aria-selected": "false", onclick: () => run(e), onpointermove: () => at !== i && choose(i) },
        sign(e.sign), el("span.name", {}, e.name), e.then && [icon("chevron-right"), el("span.then", {}, e.then)], !e.then && e.sub && el("span.sub", {}, e.sub),
        el("span.where", {}, e.keys ? el("kbd", {}, e.keys) : e.where)),
    ].filter(Boolean)));
    if (!shown.length) list.append(el("p.none", {}, `Nothing found for “${typed}”`));
    choose(0);
  };

  document.body.append(box);
  box.showModal();
  draw();
  if (app.state === "running") {
    all = [...all, ...await things(app, pages)];
    if (box.isConnected) {
      const was = shown[at];
      draw();
      choose(Math.max(0, shown.indexOf(was)));
      if (!input.value) choose(0);
    }
  }
}
