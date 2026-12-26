// The engine's own settings. They live in config.json, and only what is changed here is written.
import { get, invoke } from "../api.js";
import { wide } from "../list.js";
import { bytes, plural } from "../text.js";
import { button, controls, dialog, el, failure, say } from "../ui.js";

const MIB = 1048576;
const rests = [[60, "After a minute"], [300, "After 5 minutes"], [1800, "After 30 minutes"], [0, "Never"]];

export const settings = {
  id: "settings", title: "Settings", icon: "settings",
  mount(main, app) {
    const box = el("div.sheet.settings", {});
    const { sub } = wide(this.title, main, box);
    sub.textContent = "Used when the engine starts";

    const open = (name) => invoke("open_settings", { name }).catch((e) => say(e, { bad: true }));
    const show = async () => {
      let now;
      try {
        now = await invoke("settings");
      } catch (error) {
        box.replaceChildren(failure(error, show), button("Open config.json", () => open("config.json")));
        return;
      }
      const c = now.config;
      const form = (fields) => controls(fields.map((f) => ({ ...f, value: c[f.id] })));
      const parts = [
        ["Size", "Upper limits, nothing is set aside. Memory that containers give back goes back to macOS.", form([
          { id: "memory_mib", label: "Memory", kind: "range", min: Math.min(1024, c.memory_mib), max: now.memory_mib, step: c.memory_mib % 512 ? 1 : 512, show: (v) => `up to ${bytes(v * MIB)}` },
          { id: "cpus", label: "Processors", kind: "range", min: 1, max: now.cpus, step: 1, show: (v) => `${v} of ${now.cpus}` },
        ])],
        ["Rest", "Without containers and without anybody asking, the engine switches itself off. The next docker command wakes it in about half a second.", form([
          { id: "idle_secs", label: "Switch off", kind: "choice", options: (rests.some(([s]) => s === c.idle_secs) ? rests : [[c.idle_secs, `After ${c.idle_secs} seconds`], ...rests]) },
        ])],
        ["Network", null, form([
          { id: "lan", label: "Let other devices in this network reach published ports", kind: "check", hint: "Without it only this Mac can. A single port can still be opened with “-p 0.0.0.0:8080:80”." },
        ])],
        ["Programs for Intel processors", null, form([
          { id: "amd64", label: "Translated by", kind: "choice", options: [["fex", "FEX, the fast one"], ["qemu", "QEMU, for programs that FEX cannot run"]] },
        ])],
      ];
      const values = () => Object.assign({}, ...parts.map(([, , f]) => f.values()));
      const changes = () => Object.fromEntries(Object.entries(values()).map(([k, v]) => [k, typeof c[k] === "number" ? +v : v]).filter(([k, v]) => v !== c[k]));
      const save = el("div.save", { role: "status", hidden: true },
        el("span", {}, "Not saved yet"), button("Undo", show), button("Save", apply, { kind: "primary" }));
      async function apply() {
        try {
          await invoke("change_settings", { changes: changes() });
        } catch (error) {
          return say(error, { bad: true });
        }
        await show();
        if (app.state !== "running") return say("Saved for the next start");
        const n = (await get("/containers/json").catch(() => [])).length;
        dialog({
          title: "Restart the engine now?", action: "Restart", danger: n > 0,
          text: `Your settings are saved. They count from the next start.${n ? ` ${plural(n, "container")} will be stopped. Those that are set to start again come back.` : ""}`,
          async run() {
            await invoke("power", { on: false });
            await invoke("power", { on: true });
          },
        });
      }
      box.replaceChildren(
        el("form", { oninput: () => { save.hidden = !Object.keys(changes()).length; }, onsubmit: (e) => { e.preventDefault(); if (!save.hidden) apply(); } },
          parts.map(([title, text, f]) => el("section.card", {}, el("h3", {}, title), text && el("p", {}, text), f.nodes())), save),
        el("section.card", {}, el("h3", {}, "As a file"),
          el("p", {}, "Everything else, such as shared folders and the size of the disk, is in config.json. Docker’s own settings, such as mirrors, are in daemon.json."),
          el("div.buttons", {}, button("Open config.json", () => open("config.json"), { icon: "file" }), button("Open daemon.json", () => open("daemon.json"), { icon: "file" }))));
    };
    show();
    return {};
  },
};
