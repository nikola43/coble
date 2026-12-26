// Contrast of all visible text against what is behind it. 4.5 is the usual minimum, 3 for large text.
const c = Object.assign(document.createElement("canvas"), { width: 1, height: 1 }).getContext("2d", { willReadFrequently: true });
const rgba = (s) => { c.clearRect(0, 0, 1, 1); c.fillStyle = s; c.fillRect(0, 0, 1, 1); const [r, g, b, a] = c.getImageData(0, 0, 1, 1).data; return [r, g, b, a / 255]; };
const over = ([r, g, b, a], [R, G, B]) => [r * a + R * (1 - a), g * a + G * (1 - a), b * a + B * (1 - a), 1];
const light = ([r, g, b]) => { const f = (v) => ((v /= 255) <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4); return .2126 * f(r) + .7152 * f(g) + .0722 * f(b); };
const ratio = (a, b) => { const [x, y] = [light(a), light(b)].sort((p, q) => q - p); return (x + .05) / (y + .05); };
const base = matchMedia("(prefers-color-scheme: dark)").matches ? [30, 30, 30, 1] : [236, 236, 236, 1];
const behind = (e) => { const chain = []; for (let n = e; n; n = n.parentElement) chain.unshift(rgba(getComputedStyle(n).backgroundColor)); return chain.reduce((under, top) => over(top, under), base); };
const low = new Map(); let count = 0;
const look = (where) => {
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let t; (t = walk.nextNode());) {
    const e = t.parentElement; if (!t.data.trim() || !e.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }) || e.closest(":disabled, .xterm, .unseen, script, style")) continue;
    count++; const s = getComputedStyle(e), size = parseFloat(s.fontSize), bg = behind(e); let fg = rgba(s.color), dim = 1;
    for (let n = e; n; n = n.parentElement) dim *= +getComputedStyle(n).opacity;
    const r = ratio(over([...fg.slice(0, 3), fg[3] * dim], bg), bg), need = size >= 24 || (size >= 18.66 && s.fontWeight >= 700) ? 3 : 4.5;
    if (r < need) { const k = `${e.tagName.toLowerCase()}.${e.className} in ${e.parentElement.className || e.parentElement.tagName}`; if (!low.has(k)) low.set(k, `${where}: ${r.toFixed(2)} "${t.data.trim().slice(0, 30)}" ${k}`); }
  }
};
for (const p of [...document.querySelectorAll("[data-page]")].map((b) => b.dataset.page)) {
  await nav(p); await wait(p === "overview" ? 2500 : 600); look(p); document.querySelector(".row")?.click(); await wait(400); look(p + ", selected");
  for (const t of [...document.querySelectorAll("[role=tab]")].map((t) => t.textContent)) { if (t === "Terminal") continue; tab(t); await wait(400); look(`${p}, ${t}`); }
}
await nav("machines"); await until(() => row("harbour")); row("harbour").focus(); document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", bubbles: true })); await until(() => document.querySelector("dialog")); await wait(300); look("question"); document.querySelector("dialog").requestClose(); await wait(200);
row("harbour").querySelector("[data-action=more]").click(); await wait(200); look("menu"); document.querySelector(".menu")?.hidePopover();
return `${matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"}: ${count} texts, ${low.size ? "too weak:\n" + [...low.values()].join("\n") : "PASS all strong enough"}`;
