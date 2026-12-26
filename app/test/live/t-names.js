// Every control needs a name that VoiceOver can read, and every page exactly one current entry.
const nameOf = (e) => (e.ariaLabel || e.getAttribute("aria-labelledby")?.split(" ").map((i) => document.getElementById(i)?.textContent).join(" ") || (e.labels?.[0]?.textContent) || e.textContent || e.title || e.placeholder || "").trim();
const roles = 'button, a[href], input, select, textarea, [role=button], [role=tab], [role=option], [role=row], [role=menuitem], [role=switch], [tabindex]';
const out = []; let count = 0;
const check = (where) => {
  for (const e of document.querySelectorAll(roles)) {
    if (!e.checkVisibility({ checkOpacity: false, checkVisibilityCSS: true })) continue;
    count++;
    if (!nameOf(e)) out.push(`${where}: no name: ${e.outerHTML.slice(0, 110)}`);
    if (e.closest("[aria-hidden=true]")) out.push(`${where}: hidden but reachable: ${e.outerHTML.slice(0, 90)}`);
  }
  for (const e of document.querySelectorAll("svg")) if (e.ariaHidden !== "true" && !e.ariaLabel && e.getAttribute("role") !== "img") { out.push(`${where}: picture that is read aloud: ${e.outerHTML.slice(0, 90)}`); break; }
  const ids = [...document.querySelectorAll("[id]")].map((e) => e.id), twice = ids.filter((v, i) => ids.indexOf(v) !== i);
  if (twice.length) out.push(`${where}: id used twice: ${[...new Set(twice)]}`);
  for (const e of document.querySelectorAll("[aria-controls],[aria-labelledby],[aria-activedescendant],[aria-describedby]")) for (const a of ["aria-controls", "aria-labelledby", "aria-activedescendant", "aria-describedby"]) for (const i of (e.getAttribute(a) ?? "").split(" ").filter(Boolean)) if (!document.getElementById(i)) out.push(`${where}: ${a} points to nothing: ${i}`);
  if (document.querySelectorAll("[aria-current]").length !== 1) out.push(`${where}: current entries: ${document.querySelectorAll("[aria-current]").length}`);
  if (document.querySelectorAll("main h1").length !== 1) out.push(`${where}: h1: ${document.querySelectorAll("main h1").length}`);
};
for (const p of [...document.querySelectorAll("[data-page]")].map((b) => b.dataset.page)) {
  await nav(p); await wait(p === "activity" ? 2500 : 700);
  check(p);
  const first = document.querySelector(".row"); if (!first) continue;
  first.click(); await wait(400); check(`${p}, selected`);
  for (const t of [...document.querySelectorAll("[role=tab]")].map((t) => t.textContent)) { if (t === "Terminal") continue; tab(t); await wait(500); check(`${p}, ${t}`); }
}
return `${count} controls looked at\n${[...new Set(out)].join("\n") || "PASS all have names"}\n${ok()}`;
