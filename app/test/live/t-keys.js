const out = [], is = (what, got, want) => out.push(`${String(got) === String(want) ? "PASS" : `FAIL (${got}, wanted ${want})`} ${what}`);
const key = (k, more = {}) => document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...more }));
const stops = () => document.querySelectorAll('.body tr[tabindex="0"]').length, at = () => document.activeElement.dataset.name;
await nav("machines"); await until(() => row("harbour")); row("harbour").click(); await wait(200); tab("Files"); await until(() => document.querySelector(".body tbody tr"));
is("one Tab stop for all files", stops(), 1);
document.querySelector('.body tr[tabindex="0"]').focus(); const first = at();
key("ArrowDown"); key("ArrowDown"); is("arrow keys move the stop along", document.querySelector('.body tr[tabindex="0"]') === document.activeElement && at() !== first, true); is("still one stop", stops(), 1);
key("End"); is("End goes to the last file", document.activeElement.nextSibling, null); key("Home"); is("Home goes to the first", at(), first);
[...document.querySelectorAll(".body tbody tr")].find((r) => r.dataset.name === "etc").focus(); key("Enter"); await until(() => document.querySelector(".body table")?.ariaLabel === "Files in /etc");
is("Enter opens a folder and keeps the focus in it", document.activeElement.tagName, "TR"); is("one stop there", stops(), 1);
[...document.querySelectorAll(".body tbody tr")].find((r) => r.dataset.name === "hostname").focus(); key("Enter"); await until(() => document.querySelector("pre.preview"));
is("Enter shows a file with its name for VoiceOver", document.activeElement.ariaLabel, "hostname"); key("Escape"); await until(() => document.querySelector(".body tbody tr")); is("Escape goes back to the same file", at(), "hostname");
key("Backspace"); await until(() => document.querySelector(".body table")?.ariaLabel === "Files in /"); is("Backspace goes up to the same folder", at(), "etc");
// A question: where the focus goes, and where it returns to.
document.querySelector('.row[aria-selected=true]').focus(); const before = document.activeElement; key("Backspace"); await until(() => document.querySelector("dialog"));
is("the safe answer has the focus when something is deleted", document.activeElement.textContent, "Cancel"); document.querySelector("dialog").requestClose(); await until(() => !document.querySelector("dialog"));
is("the focus returns to the row", document.activeElement === before, true); is("nothing was deleted", !!row("harbour"), true);
// Menus.
const more = row("harbour").querySelector("[data-action=more]"); more.focus(); more.click(); await until(() => document.querySelector(".menu")); await wait(80); is("a menu takes the focus", !!document.activeElement.closest(".menu"), true); key("End"); const last = document.activeElement; key("ArrowDown"); is("a menu goes round", document.activeElement !== last && !!document.activeElement.closest(".menu"), true); document.activeElement.closest(".menu").hidePopover(); await wait(100); is("the focus returns to its button", document.activeElement === more, true);
out.push(ok()); return out.join("\n");
