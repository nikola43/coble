import { invoke } from "../api.js";
import { card, head, LogView } from "../tabs.js";
import { ago, duration, plural } from "../text.js";
import { button, copy, copyable, el, empty, failure, spinner } from "../ui.js";

const key = (b) => b.ref.split("/").at(-1);
const took = (b) => (b.completed_at ? duration(Date.parse(b.completed_at) - Date.parse(b.created_at)) : "still running");

/** The folder it was built from says more than what buildx calls it. */
function title({ ref, name, source }) {
  const folder = source?.LocalPath?.replace(/\/+$/, "").split("/").at(-1);
  const file = source?.DockerfilePath?.split("/").at(-1);
  if (folder && folder !== "-") return file && file !== "Dockerfile" ? `${folder}, ${file}` : folder;
  return name || `Build ${key({ ref }).slice(0, 8)}`;
}

function row(b) {
  const good = b.status === "Completed", going = b.status === "Running";
  return {
    key: key(b), name: title(b), detail: `${took(b)} · ${ago(b.created_at)}`,
    icon: going ? "loader-circle" : good ? "circle-check" : "circle-x", tone: going ? "warn" : good ? "good" : "bad", data: b,
  };
}

const INSTALL = "brew install docker docker-buildx";

export const builds = {
  id: "builds", title: "Builds", icon: "hammer", kinds: ["image"],
  sorts: [{ id: "new", label: "Newest first", compare: (a, b) => Date.parse(b.data.created_at) - Date.parse(a.data.created_at) }],
  async load(_, page) {
    page.missing = false;
    try {
      return [{ rows: (await invoke("builds")).map(row) }];
    } catch (error) {
      if (error !== "no-buildx") throw error;
      page.missing = true;
      return [];
    }
  },
  subtitle: (groups) => plural(groups.flatMap((g) => g.rows).length, "build"),
  tabs: () => [{
    id: "build", title: "Build",
    show(body, r) {
      let closed = false;
      body.append(el("div.empty.late", {}, spinner("Loading")));
      invoke("builds", { id: r.key }).then(({ detail: d, log }) => {
        if (closed) return;
        const failed = r.tone === "bad", folder = r.data.source?.LocalPath ?? d.Context;
        body.replaceChildren(el("div.info.above", {},
          head({ picture: r.icon, tone: r.tone, name: r.name, state: failed ? "Failed" : r.tone === "warn" ? "Still running" : "Finished" }),
          card(null, [
            ["Problem", d.Error?.Message],
            ["Took", took(r.data)],
            ["Started", ago(d.StartedAt)],
            ["Steps", `${d.NumCompletedSteps ?? r.data.completed_steps} of ${d.NumTotalSteps ?? r.data.total_steps}, ${plural(d.NumCachedSteps ?? r.data.cached_steps, "step")} from the cache`],
            ["Folder", folder === "-" ? "none, the Dockerfile was piped in" : folder && copyable(folder)],
            ["Dockerfile", d.Dockerfile],
            ["Target", d.Target],
            ["Platform", d.Platform?.join?.(", ") ?? d.Platform],
          ])));
        const view = new LogView(body, { waiting: "This build wrote nothing" });
        view.write(log.endsWith("\n") ? log : `${log}\n`);
      }, (error) => closed || body.replaceChildren(failure(error)));
      return { close() { closed = true; } };
    },
  }],
  nothing: (page) => (page.missing
    ? empty("hammer", "One tool is missing", "The history of builds is read with Docker’s buildx command, which is not on this Mac. Install it with Homebrew:",
      el("code.chip", {}, INSTALL), button("Copy Command", () => copy(INSTALL)), button("Look Again", () => page.refresh()))
    : empty("hammer", "No builds", "Build an image with “docker build” and it appears here.")),
};
