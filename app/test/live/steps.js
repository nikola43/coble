window.errors ??= []; if (!window.hooked) { window.hooked = 1; addEventListener("error", (e) => errors.push(e.message + " " + e.filename + ":" + e.lineno)); addEventListener("unhandledrejection", (e) => errors.push("rejected: " + (e.reason?.stack ?? e.reason))); addEventListener("securitypolicyviolation", (e) => errors.push("csp: " + e.violatedDirective + " " + e.blockedURI + " " + e.sourceFile)); }
window.wait = (ms) => new Promise((r) => setTimeout(r, ms));
window.row = (name) => [...document.querySelectorAll(".row")].find((r) => r.querySelector(".name").textContent === name);
window.tab = async (name) => { [...document.querySelectorAll("[role=tab]")].find((t) => t.textContent === name).click(); await wait(500); };
window.nav = async (id) => { document.querySelector(`[data-page=${id}]`).click(); await wait(500); };
window.type = async (text) => { const t = document.querySelector(".body .xterm-helper-textarea"); for (const ch of text) { if (ch === "\n") t.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", keyCode: 13, which: 13, bubbles: true, cancelable: true })); else { const d = new DataTransfer(); d.setData("text/plain", ch); t.dispatchEvent(new ClipboardEvent("paste", { clipboardData: d, bubbles: true, cancelable: true })); } await wait(15); } };
window.screenText = () => [...document.querySelectorAll(".body .xterm-rows > div")].map((d) => d.textContent.trimEnd()).join("\n").trim();
window.until = async (f, ms = 6000) => { const end = Date.now() + ms; for (;;) { const v = await f(); if (v) return v; if (Date.now() > end) throw new Error("timeout: " + f); await wait(40); } };
window.ok = () => errors.join("\n") || "no errors";
await until(() => document.querySelector(".row, .note .empty, .wide"));
window.fill = (v) => { for (const [k, x] of Object.entries(v)) { const f = document.getElementById("field-" + k); if (typeof x === "boolean") f.checked = x; else f.value = x; } };
window.submit = () => document.querySelector("dialog button[type=submit]").click();
window.problem = () => { const p = document.querySelector("dialog .problem"); return p && !p.hidden && p.textContent; };
window.gone = () => until(() => !document.querySelector("dialog"), 60000);
