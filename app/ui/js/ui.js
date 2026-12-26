// Small building blocks. Text from containers only ever becomes text nodes, never markup.
import { flagOf } from "./flag.js";

/** el("button.primary", { onclick }, "Text", child) */
export function el(spec, props, ...children) {
  const [tag, ...classes] = spec.split(".");
  const node = document.createElement(tag);
  if (classes.length) node.className = classes.join(" ");
  for (const [key, value] of Object.entries(props ?? {})) {
    if (value == null || value === false) continue;
    if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (key in node && key !== "popover") node[key] = value;
    else node.setAttribute(key, value === true ? "" : value);
  }
  node.append(...children.flat().filter((c) => c != null && c !== false));
  return node;
}

const SVG = "http://www.w3.org/2000/svg";
function svg(tag, attributes, ...children) {
  const node = document.createElementNS(SVG, tag);
  for (const [key, value] of Object.entries(attributes)) node.setAttribute(key, value);
  node.append(...children);
  return node;
}

export const icon = (name, extra = "") =>
  svg("svg", { class: `icon ${extra}`, "aria-hidden": "true" }, svg("use", { href: `#i-${name}` }));

const flag = (image) => {
  const { field, charge, shape } = flagOf(image);
  return svg("svg", { class: "flag", viewBox: "0 0 24 24", "aria-hidden": "true" },
    svg("path", { fill: field, d: "M0 0h24v24H0z" }), svg("path", { fill: charge, d: shape }));
};

/**
 * What stands in front of a name: the flags of the images behind it, or a picture.
 * @param of { flags, icon, tone, dot } `dot` is for what can run, and shows whether it does
 */
export const sign = ({ flags = [], icon: name, tone, dot }, big) =>
  el(`span.sign${tone ? `.${tone}` : ""}${dot ? ".dot" : ""}${big ? ".big" : ""}`, {},
    el(`span.cloth${flags.length > 1 ? ".many" : flags.length ? "" : ".plain"}`, {}, flags.length ? flags.slice(0, 4).map(flag) : icon(name)));

/** The boat from the app's icon. @param cargo how many containers it carries, up to three */
export function boat(cargo = 0) {
  const box = (x, y, c) => svg("rect", { x, y, width: 21, height: 21, rx: 3.5, class: c });
  return svg("svg", { class: "boat", viewBox: "0 0 120 104", "aria-hidden": "true" },
    ...[box(28, 28, "cargo-a"), box(52, 28, "cargo-b"), box(40, 4, "cargo-c")].slice(0, cargo),
    svg("path", { class: "hull", d: "M7 53h72c15 0 26-10 31-21 1 29-7 54-32 54H32C14 86 8 70 7 53z" }),
    svg("path", { class: "stripe", d: "M12 63h77" }),
    svg("path", { class: "wave", d: "M0 84c10-6 20-6 30 0s20 6 30 0 20-6 30 0 20 6 30 0v20H0z" }));
}

/** A quiet harbour at night, for when there is nothing to do. */
export const harbour = () => el("div.harbour", {},
  svg("svg", { viewBox: "0 0 280 120", "aria-hidden": "true" },
    svg("path", { class: "moon", d: "M226 14a20 20 0 1 0 17 31 16 16 0 1 1-17-31z" }),
    ...[[34, 30, 1.6], [66, 14, 1.1], [104, 34, 1.1], [172, 20, 1.6], [196, 52, 1.1], [258, 74, 1.3], [18, 66, 1.1]].map(([cx, cy, r]) => svg("circle", { class: "star", cx, cy, r })),
    svg("path", { class: "swell", d: "M0 108c12-5 23-5 35 0s23 5 35 0 23-5 35 0 23 5 35 0 23-5 35 0 23 5 35 0 23-5 35 0 23 5 35 0" })),
  boat());

/** Something on another page, and the way there. @param of what `sign` takes */
export const thing = (of, name, text, run) => el("button.thing", { type: "button", onclick: run },
  sign(of), el("span.names", {}, el("span.name", {}, name), text && el("span.sub", {}, text)), icon("chevron-right"));

/** A share between 0 and 1. The figure always stands next to it, so this one is not read aloud. */
export const meter = (share) => el("span.meter", { "aria-hidden": "true" }, el("i", { style: `width: ${Math.min(100, share * 100).toFixed(1)}%` }));

/** A button that is only an icon, so its label is spoken and shown on hover. */
export const round = (label, name, onclick, props) =>
  el("button.round", { type: "button", "aria-label": label, title: label, onclick, ...props }, icon(name));

export const button = (label, onclick, { kind = "", icon: name, ...props } = {}) =>
  el(`button.button${kind && `.${kind}`}`, { type: "button", onclick, ...props }, name && icon(name), el("span", {}, label));

export const spinner = (label = "Working") => el("span.spinner", { role: "img", "aria-label": label }, icon("loader-circle"));

/** The big message in an empty pane. @param picture the name of an icon, or a drawing */
export const empty = (picture, title, text, ...actions) =>
  el("div.empty", {}, typeof picture === "string" ? el("span.medal", {}, icon(picture)) : picture, title && el("h2", {}, title), text && el("p", {}, text), ...actions);

export const failure = (error, retry) =>
  empty("triangle-alert", "This did not work", String(error?.message ?? error), retry && button("Try Again", retry));

export function say(text, { bad = false } = {}) {
  const note = el(`div.toast${bad ? ".bad" : ""}`, { role: bad ? "alert" : null },
    icon(bad ? "triangle-alert" : "check"), el("span", {}, String(text?.message ?? text)),
    round("Dismiss", "x", () => note.remove()));
  const box = document.getElementById("toasts");
  box.append(note);
  while (box.children.length > 4) box.firstChild.remove();
  setTimeout(() => note.remove(), bad ? 12000 : 3500);
}

export async function copy(text) {
  await navigator.clipboard.writeText(text);
  say("Copied");
}

export const copyable = (text, shown = text) =>
  el("span.copyable", {}, el("span", { title: text }, shown), round("Copy", "copy", () => copy(text)));

/** @param items {label, icon, run, danger, disabled, checked}, or null for a line */
export function menu(at, items) {
  const box = el("div.menu", { popover: "auto", role: "menu" });
  for (const item of items) {
    if (!item) {
      box.append(el("hr"));
      continue;
    }
    const toggle = "checked" in item;
    box.append(el(`button${item.danger ? ".danger" : ""}`, {
      type: "button",
      role: toggle ? "menuitemcheckbox" : "menuitem",
      "aria-checked": toggle ? String(!!item.checked) : null,
      disabled: item.disabled,
      title: item.why,
      onclick() { box.hidePopover(); item.run(); },
    }, toggle ? icon("check", item.checked ? "" : "blank") : icon(item.icon ?? "chevron-right"), item.label));
  }
  box.addEventListener("keydown", (e) => {
    const all = [...box.querySelectorAll("button:enabled")];
    const now = all.indexOf(document.activeElement);
    const next = { ArrowDown: now + 1, ArrowUp: now < 0 ? -1 : now - 1 + all.length, Home: 0, End: -1 }[e.key];
    if (next === undefined) return;
    e.preventDefault();
    all.at(next % all.length).focus();
  });
  box.addEventListener("toggle", (e) => e.newState === "closed" && box.remove());
  document.body.append(box);
  box.showPopover();
  const from = at instanceof Element ? at.getBoundingClientRect() : { left: at.x, right: at.x, top: at.y, bottom: at.y };
  const { width, height } = box.getBoundingClientRect();
  const below = from.bottom + 4;
  box.style.left = `${Math.max(8, Math.min(from.left, innerWidth - width - 8))}px`;
  box.style.top = `${below + height < innerHeight - 8 ? below : Math.max(8, from.top - height - 4)}px`;
  box.querySelector("button:enabled")?.focus();
}

/**
 * The labelled controls of a form.
 * @param fields {id, label, hint, value, placeholder, required, more, list,
 *   kind: "text"|"area"|"check"|"choice"|"range", options, min, max, step, show}
 *   `more` puts a field behind "More options", `list` offers values while typing
 */
export function controls(fields) {
  const inputs = fields.map((f) => {
    const id = `field-${f.id}`;
    const common = { id, name: f.id, required: f.required, "aria-describedby": f.hint && `${id}-hint` };
    const typed = { ...common, value: f.value ?? "", placeholder: f.placeholder ?? "", autocomplete: "off", autocapitalize: "off", spellcheck: false, autocorrect: "off" };
    if (f.kind === "area") return el("textarea", { ...typed, rows: 2 });
    if (f.kind === "check") return el("input", { ...common, type: "checkbox", switch: true, checked: !!f.value });
    if (f.kind === "choice") {
      return el("select", common, f.options.map(([value, label]) => el("option", { value, selected: value === f.value }, label)));
    }
    if (f.kind === "range") return el("input", { ...common, type: "range", min: f.min, max: f.max, step: f.step, value: f.value });
    const input = el("input", { ...typed, type: "text" });
    if (f.list) input.setAttribute("list", `${id}-list`); // only as an attribute, the property cannot be set
    return input;
  });
  const box = (f, input) => {
    const hint = f.hint && el("small", { id: `${input.id}-hint` }, f.hint);
    if (f.kind === "check") return el("div.field.check", {}, el("label", {}, input, f.label), hint);
    const label = el("label", { htmlFor: input.id }, f.label);
    if (f.kind !== "range") {
      return el("div.field", {}, label, input, f.list && el("datalist", { id: `${input.id}-list` }, f.list.map((value) => el("option", { value }))), hint);
    }
    const now = el("output", { htmlFor: input.id });
    const tell = () => {
      input.ariaValueText = now.textContent = f.show(+input.value);
      input.style.setProperty("--at", `${((input.value - f.min) / (f.max - f.min)) * 100}%`);
    };
    input.addEventListener("input", tell);
    tell();
    return el("div.field.range", {}, label, now, input, hint);
  };
  return {
    inputs,
    nodes: (more = false) => fields.flatMap((f, i) => (!!f.more === more ? [box(f, inputs[i])] : [])),
    values: () => Object.fromEntries(inputs.map((i) => [i.name, i.type === "checkbox" ? i.checked : i.type === "range" ? +i.value : i.value.trim()])),
  };
}

/**
 * Asks before something happens, with or without a form. `run(values, { progress, signal })` does
 * it while the dialog shows progress; what it throws is shown and the person can correct it.
 * Resolves to true when it is done, to false when the person changed their mind.
 *
 * @param now for something that was already asked for: starts at once and only shows progress
 * @param fields see `controls`
 */
export function dialog({ title, text, fields = [], action, danger = false, now = false, run = () => {} }) {
  return new Promise((resolve) => {
    let work = null, done = false;
    const form = controls(fields);
    const problem = el("p.problem", { role: "alert", hidden: true });
    const status = el("span", {}), bar = el("progress", { max: 1 });
    const progress = el("div.progress", { role: "status", hidden: true }, bar, status);
    const go = el(`button.button.${danger ? "danger" : "primary"}`, { type: "submit" }, action);
    const cancel = button("Cancel", () => box.close());
    const page = el("form", {
      async onsubmit(e) {
        e.preventDefault();
        if (work) return;
        work = new AbortController();
        const values = form.values();
        problem.hidden = true;
        go.disabled = true;
        const busy = setTimeout(() => { progress.hidden = false; }, 150);
        try {
          await run(values, {
            signal: work.signal,
            progress(text, part) {
              status.textContent = text;
              if (part === undefined) bar.removeAttribute("value");
              else bar.value = part;
            },
          });
          done = true;
          box.close();
        } catch (error) {
          if (work.signal.aborted) return;
          problem.textContent = String(error?.message ?? error);
          problem.hidden = false;
          go.disabled = false;
        } finally {
          clearTimeout(busy);
          progress.hidden = true;
          work = null;
        }
      },
    },
    el("h2", { id: "dialog-title" }, title),
    [text].flat().filter(Boolean).map((t) => (t instanceof Node ? t : el("p", {}, t))),
    form.nodes(),
    fields.some((f) => f.more) && el("details.more", { open: fields.some((f) => f.more && f.value) },
      el("summary", {}, icon("chevron-right"), "More options"), form.nodes(true)),
    problem, progress,
    el("div.buttons", {}, cancel, go));
    const box = el("dialog", {
      "aria-labelledby": "dialog-title",
      onclose() {
        work?.abort();
        box.remove();
        resolve(done);
      },
    }, page);
    document.body.append(box);
    box.showModal();
    // Return must never delete something by accident, so a dangerous question starts on Cancel.
    (danger || now ? cancel : form.inputs[0] ?? go).focus();
    if (now) page.requestSubmit();
  });
}

const SAMPLES = 60;

/** A number with its recent history. Moving over the history reads the older values. */
export class Tile {
  #samples = [];
  #format; #floor; #value; #note; #line; #area; #hair;

  /** @param floor the smallest top of the scale, so that noise does not look like a mountain */
  constructor(name, picture, format, floor) {
    this.#format = format;
    this.#floor = floor;
    this.#value = el("div.tile-value", {}, "–");
    this.#note = el("div.tile-note", {});
    this.#line = svg("path", { class: "line" });
    this.#area = svg("path", { class: "area" });
    this.#hair = svg("path", { class: "hair" });
    const graph = svg("svg", { class: "graph", viewBox: `0 0 ${SAMPLES - 1} 100`, preserveAspectRatio: "none", "aria-hidden": "true" },
      this.#area, this.#line, this.#hair);
    graph.addEventListener("pointermove", (e) => {
      const box = graph.getBoundingClientRect();
      const x = Math.round(((e.clientX - box.left) / box.width) * (SAMPLES - 1));
      const i = this.#samples.length - SAMPLES + x;
      if (this.#samples[i]) this.#show(this.#samples[i], x);
    });
    graph.addEventListener("pointerleave", () => this.#show(this.#samples.at(-1)));
    this.node = el("div.tile", {}, el("div.tile-name", {}, icon(picture), name), this.#value, this.#note, graph);
  }

  push(value, note = "") {
    this.#samples.push({ value, note, at: Date.now() });
    if (this.#samples.length > SAMPLES) this.#samples.shift();
    const top = Math.max(this.#floor, ...this.#samples.map((s) => s.value * 1.15));
    const first = SAMPLES - this.#samples.length;
    const points = this.#samples.map((s, i) => `${first + i},${(98 - (s.value / top) * 96).toFixed(1)}`);
    if (points.length > 1) {
      this.#line.setAttribute("d", `M${points.join("L")}`);
      this.#area.setAttribute("d", `M${first},100L${points.join("L")}L${SAMPLES - 1},100Z`);
    }
    if (!this.#hair.hasAttribute("d")) this.#show(this.#samples.at(-1));
  }

  #show(sample, x) {
    if (!sample) return;
    this.#value.textContent = this.#format(sample.value);
    const age = Math.round((Date.now() - sample.at) / 1000);
    this.#note.textContent = x === undefined ? sample.note : `${age} s ago`;
    if (x === undefined) this.#hair.removeAttribute("d");
    else this.#hair.setAttribute("d", `M${x},0V100`);
  }
}
