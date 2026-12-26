// Small building blocks. Text from containers only ever becomes text nodes, never markup.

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

/** A button that is only an icon, so its label is spoken and shown on hover. */
export const round = (label, name, onclick, props) =>
  el("button.round", { type: "button", "aria-label": label, title: label, onclick, ...props }, icon(name));

export const button = (label, onclick, { kind = "", icon: name, ...props } = {}) =>
  el(`button.button${kind && `.${kind}`}`, { type: "button", onclick, ...props }, name && icon(name), label);

export const spinner = (label = "Working") => el("span.spinner", { role: "img", "aria-label": label }, icon("loader-circle"));

/** The big message in an empty pane. */
export const empty = (name, title, text, ...actions) =>
  el("div.empty", {}, name && icon(name), title && el("h2", {}, title), text && el("p", {}, text), ...actions);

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
 * Asks before something happens, with or without a form. `run(values, { progress, signal })` does
 * it while the dialog shows progress; what it throws is shown and the person can correct it.
 * Resolves to true when it is done, to false when the person changed their mind.
 *
 * @param now for something that was already asked for: starts at once and only shows progress
 * @param fields {id, label, hint, value, placeholder, kind: "text"|"area"|"check"|"choice", options, required}
 */
export function dialog({ title, text, fields = [], action, danger = false, now = false, run = () => {} }) {
  return new Promise((resolve) => {
    let work = null, done = false;
    const inputs = fields.map((f) => {
      const id = `field-${f.id}`;
      const common = { id, name: f.id, required: f.required, "aria-describedby": f.hint && `${id}-hint` };
      const typed = { ...common, value: f.value ?? "", placeholder: f.placeholder ?? "", autocomplete: "off", autocapitalize: "off", spellcheck: false, autocorrect: "off" };
      if (f.kind === "area") return el("textarea", { ...typed, rows: 2 });
      if (f.kind === "check") return el("input", { ...common, type: "checkbox", checked: !!f.value });
      if (f.kind === "choice") {
        return el("select", common, f.options.map(([value, label]) => el("option", { value, selected: value === f.value }, label)));
      }
      return el("input", { ...typed, type: "text" });
    });
    const problem = el("p.problem", { role: "alert", hidden: true });
    const status = el("span", {}), bar = el("progress", { max: 1 });
    const progress = el("div.progress", { role: "status", hidden: true }, bar, status);
    const go = el(`button.button.${danger ? "danger" : "primary"}`, { type: "submit" }, action);
    const cancel = button("Cancel", () => box.close());
    const form = el("form", {
      async onsubmit(e) {
        e.preventDefault();
        if (work) return;
        work = new AbortController();
        const values = Object.fromEntries(inputs.map((i) => [i.name, i.type === "checkbox" ? i.checked : i.value.trim()]));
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
    fields.map((f, i) => {
      const hint = f.hint && el("small", { id: `field-${f.id}-hint` }, f.hint);
      if (f.kind === "check") return el("div.field.check", {}, el("label", {}, inputs[i], f.label), hint);
      return el("div.field", {}, el("label", { htmlFor: inputs[i].id }, f.label), inputs[i], hint);
    }),
    problem, progress,
    el("div.buttons", {}, cancel, go));
    const box = el("dialog", {
      "aria-labelledby": "dialog-title",
      onclose() {
        work?.abort();
        box.remove();
        resolve(done);
      },
    }, form);
    document.body.append(box);
    box.showModal();
    // Return must never delete something by accident, so a dangerous question starts on Cancel.
    (inputs[0] ?? (danger || now ? cancel : go)).focus();
    if (now) form.requestSubmit();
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
    this.#line.setAttribute("d", `M${points.join("L")}`);
    this.#area.setAttribute("d", `M${first},100L${points.join("L")}L${SAMPLES - 1},100Z`);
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
