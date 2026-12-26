// Looking at the files of a container, a machine or a volume.
import { invoke } from "./api.js";
import { copy, el, empty, failure, icon, round, say } from "./ui.js";
import { ago, bytes } from "./text.js";

const pictures = { d: "folder", f: "file", l: "file-symlink" };

/**
 * @param place row => { root, name, mounts? }, or null when there is nothing to look into. What is
 *   mounted at a path lives somewhere else in the engine, so `mounts` says where: { at, root }.
 */
export const files = (place) => ({
  id: "files", title: "Files", needs: (row) => place(row)?.root,
  show(body, row) {
    const at = place(row);
    if (!at) {
      body.append(empty("folder", "Not running", "Start it to look at its files."));
      return;
    }
    let path = "/", turn = 0;
    const crumbs = el("nav.crumbs", { "aria-label": "Folder" });
    const tools = el("span.tool-buttons", {});
    const view = el("div.files", {});
    body.append(el("div.browser", {}, el("div.tools", {}, crumbs, tools), view));
    const join = (name) => `${path === "/" ? "" : path}/${name}`;
    const up = () => path.slice(0, path.lastIndexOf("/")) || "/";

    const real = (path) => {
      const under = (m) => path === m.at || path.startsWith(`${m.at}/`);
      const m = (at.mounts ?? []).filter(under).sort((a, b) => b.at.length - a.at.length)[0];
      return m ? { root: m.root, path: path.slice(m.at.length) || "/" } : { root: at.root, path };
    };

    const save = async (file) => {
      try {
        await invoke("save", real(file));
        say("Saved to Downloads");
      } catch (error) {
        say(error, { bad: true });
      }
    };

    const bar = (to, ...buttons) => {
      const parts = to.split("/").filter(Boolean);
      crumbs.replaceChildren(
        el("button", { type: "button", onclick: () => list("/") }, at.name),
        ...parts.flatMap((part, i) => ["›", el("button", {
          type: "button", "aria-current": i === parts.length - 1 ? "location" : null,
          onclick: () => list(`/${parts.slice(0, i + 1).join("/")}`),
        }, part)]));
      tools.replaceChildren(round("Copy path", "copy", () => copy(to)), ...buttons);
    };

    const list = async (to, focus) => {
      const mine = ++turn;
      let entries;
      try {
        entries = await invoke("files", real(to));
      } catch (error) {
        if (mine !== turn) return;
        if (path === to) view.replaceChildren(failure(error, () => list(to)));
        else say(error, { bad: true });
        return;
      }
      if (mine !== turn) return;
      path = to;
      bar(to);
      view.replaceChildren(entries.length ? el("table", { role: "grid", "aria-label": `Files in ${to}` },
        el("thead", {}, el("tr", {}, ["Name", "Size", "Changed", "Access"].map((t) => el("th", { scope: "col" }, t)))),
        el("tbody", { onkeydown: keys }, entries.map((e) => el("tr", {
          tabIndex: -1, ondblclick: () => enter(e), "data-name": e.name,
        },
        el("td", {}, el("span.file", {}, icon(pictures[e.kind] ?? "file", e.kind === "d" ? "accent" : ""), el("span", { title: e.name }, e.name))),
        el("td", {}, e.kind === "f" ? bytes(e.size) : ""),
        el("td", {}, ago(e.modified)),
        el("td", {}, rights(e.mode)))))) : empty("folder", null, "This folder is empty"));
      view.scrollTop = 0;
      const rows = [...view.querySelectorAll("tbody tr")];
      rows.forEach((r, i) => { r.entry = entries[i]; });
      const start = rows.find((r) => r.dataset.name === focus) ?? rows[0];
      if (start) start.tabIndex = 0;
      if (focus !== undefined) start?.focus();
    };

    const enter = async (e) => {
      const to = join(e.name);
      if (e.kind === "d") return list(to, null);
      if (e.kind === "o") return say("This is a device or a socket, there is nothing to show");
      // A link can lead to a folder, only the other side knows.
      if (e.kind === "l" && await invoke("files", real(to)).then(() => true, () => false)) return list(to, null);
      const mine = ++turn;
      try {
        const { text, cut } = await invoke("preview", real(to));
        if (mine !== turn) return;
        bar(to, round("Save to Downloads", "download", () => save(to)), round("Back to the folder", "x", () => list(path, e.name)));
        view.replaceChildren(text === null
          ? empty("file", "Not a text file", `${bytes(e.size)}. Save it to open it on the Mac.`)
          : el("pre.preview", { tabIndex: 0, role: "region", "aria-label": e.name, onkeydown: (k) => k.key === "Escape" && list(path, e.name) },
            text, cut && el("p", {}, "Only the beginning is shown. Save the file to see all of it.")));
        view.querySelector("pre")?.focus();
      } catch (error) {
        say(error, { bad: true });
      }
    };

    const keys = (k) => {
      const now = k.target.closest("tr"), all = now.parentNode.rows;
      const next = { ArrowDown: now.nextSibling, ArrowUp: now.previousSibling, Home: all[0], End: all[all.length - 1] }[k.key];
      if (next) next.focus();
      else if (k.key === "Enter" || k.key === "ArrowRight") enter(now.entry);
      else if ((k.key === "Backspace" || k.key === "ArrowLeft") && path !== "/") list(up(), path.slice(path.lastIndexOf("/") + 1));
      else return;
      k.preventDefault();
    };

    // One stop for the Tab key, the arrow keys do the rest.
    view.addEventListener("focusin", ({ target }) => {
      if (!target.entry) return;
      const old = view.querySelector('tr[tabindex="0"]');
      if (old) old.tabIndex = -1;
      target.tabIndex = 0;
    });

    bar("/");
    list("/");
    return { close: () => { turn++; } };
  },
});

const rights = (mode) => [6, 3, 0].map((s) => ["r", "w", "x"].map((c, i) => ((mode >> s) & (4 >> i) ? c : "-")).join("")).join("");
