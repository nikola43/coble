import { act, get, pull } from "../api.js";
import { byName, removeUnused } from "../list.js";
import { card, fold, info, things } from "../tabs.js";
import { ago, bytes, plural } from "../text.js";
import { button, copyable, dialog, el, empty, failure, meter } from "../ui.js";
import { newContainer, short, visit } from "./containers.js";

const NATIVE = "arm64";

function row(i) {
  const tags = (i.RepoTags ?? []).filter((t) => t !== "<none>:<none>").map(short);
  const image = i.Manifests?.find((m) => m.Kind === "image" && m.Available)?.ImageData?.Platform;
  const arch = image && [image.architecture, image.variant !== "v8" && image.variant].filter(Boolean).join("/");
  const used = i.Containers > 0, name = tags[0] ?? `Untagged ${i.Id.slice(7, 19)}`;
  const why = used ? `Used by ${plural(i.Containers, "container")}` : undefined;
  const self = {
    key: i.Id, name: tags.join(" ") || name, title: tags.length > 1 ? `${name} and ${tags.length - 1} more` : name,
    detail: `${bytes(i.Size)} · ${ago(i.Created)}`, sign: tags.length ? { flags: [tags[0]] } : { icon: "package" }, tone: used ? "on" : "",
    state: [bytes(i.Size), used ? `used by ${plural(i.Containers, "container")}` : "not used by any container"].join(", "),
    badge: arch && arch !== NATIVE ? arch : null, data: { ...i, tags, arch },
    remove: (page) => !used && remove(self, page),
    buttons: (page) => [tags.length && { label: "New Container", icon: "play", kind: "primary", run: () => newContainer(page, { image: tags[0] }) }],
    actions: (page) => [{ label: `Delete ${name}`, icon: "trash-2", disabled: used, why, run: () => remove(self, page) }],
    menu: (page) => [
      { label: "New Container…", icon: "play", disabled: !tags.length, run: () => newContainer(page, { image: tags[0] }) },
      { label: "Pull Again", icon: "download", disabled: !tags.length, run: () => pullImage(page, tags[0]) },
      { label: "Copy Name", icon: "copy", disabled: !tags.length, run: () => navigator.clipboard.writeText(tags[0]) },
      null,
      { label: "Delete…", icon: "trash-2", danger: true, disabled: used, why, run: () => remove(self, page) },
    ],
  };
  return self;
}

const path = (name) => `/images/${name.split("/").map(encodeURIComponent).join("/")}`;

/** Name by name and never with `force`, so the engine still refuses what a container needs. */
async function erase({ key, data }) {
  for (const name of data.tags.length ? data.tags : [key]) await act("DELETE", path(name));
}

const remove = ({ key, title, data }, page) => dialog({
  title: `Delete the image “${title}”?`,
  text: [`Frees up to ${bytes(data.Size)}. ${data.tags.length ? "It can be downloaded again if it came from a registry." : ""}`, data.tags.length > 1 && data.tags.join(", ")],
  action: "Delete", danger: true,
  async run() {
    await erase({ key, data });
    await page.refresh();
  },
});

const pullImage = (page, image = "") => dialog({
  title: "Pull Image", action: "Pull",
  fields: [
    { id: "image", label: "Name", value: image, placeholder: "postgres:18", required: true, hint: "From Docker Hub, or with a registry in front: ghcr.io/owner/app:1.2" },
    { id: "platform", label: "Processor", kind: "choice", value: "", options: [["", "The best for this Mac"], ["linux/arm64", "arm64"], ["linux/amd64", "amd64, translated and slower"]] },
  ],
  async run({ image, platform }, ui) {
    await pull(image, ui, platform);
    const { Id } = await act("GET", `${path(image)}/json`);
    page.app.go("images", Id);
  },
});

/** Where the size of an image comes from, the newest step first. */
const layers = {
  id: "layers", title: "Layers",
  show(body, { key }) {
    const box = el("ol.layers", {});
    body.append(box);
    get(`/images/${key}/history`).then((list) => {
      const most = Math.max(1, ...list.map((l) => l.Size));
      box.replaceChildren(...list.map((l) => {
        const step = l.CreatedBy.replace(/^\/bin\/sh -c #\(nop\)\s*/, "").replace(/^(RUN )?\/bin\/sh -c /, "RUN ").replace(/ # buildkit$/, "") || l.Comment;
        return el("li", {}, el("strong", {}, l.Size ? bytes(l.Size) : "–"), l.Size ? meter(l.Size / most) : el("span", {}), el("code", { title: step }, step));
      }));
    }, (error) => box.replaceChildren(failure(error)));
  },
};

export const images = {
  id: "images", title: "Images", icon: "package", kinds: ["image", "container"],
  sorts: [
    { id: "name", label: "Name", compare: byName },
    { id: "size", label: "Largest first", compare: (a, b) => b.data.Size - a.data.Size },
    { id: "new", label: "Newest first", compare: (a, b) => b.data.Created - a.data.Created },
  ],
  more: (page) => {
    const unused = page.groups.find((g) => g.title === "Unused")?.rows ?? [];
    return [{
      label: "Delete All Unused…", icon: "trash-2", danger: true, disabled: !unused.length,
      run: () => dialog({
        title: `Delete ${plural(unused.length, "unused image")}?`,
        text: ["Images you built here and did not push are gone for good:", unused.map((r) => r.title).join(", ")],
        action: "Delete All", danger: true,
        run: () => removeUnused(page, unused, erase),
      }),
    }];
  },
  add: { label: "Pull Image", run: (page) => pullImage(page) },
  async load() {
    const [list, usage] = await Promise.all([get("/images/json?manifests=1"), get("/system/df?type=image")]);
    const rows = list.map(row);
    const groups = [{ title: "In use", rows: rows.filter((r) => r.tone) }, { title: "Unused", rows: rows.filter((r) => !r.tone) }];
    return Object.assign(groups, { total: usage.ImageUsage?.TotalSize ?? usage.LayersSize });
  },
  subtitle: ({ total }) => `${bytes(total ?? 0)} in total`,
  tabs: () => [info(async ({ key, data }, page) => {
    const [i, containers] = await Promise.all([get(`/images/${key}/json`), get("/containers/json?all=1")]);
    const c = i.Config ?? {}, line = (v) => (v?.length ? copyable(v.join(" ")) : null);
    return [
      card(null, [
        ["Names", data.tags.map((t) => copyable(t))],
        ["ID", copyable(i.Id, i.Id.slice(7, 19))],
        ["Size", bytes(data.Size)],
        ["Created", ago(i.Created)],
        ["Platform", `${i.Os}/${data.arch ?? i.Architecture}${data.arch && data.arch !== NATIVE ? ", translated on this Mac" : ""}`],
      ]),
      things("Used by", containers.filter((x) => x.ImageID === key || x.Image === key).map((x) => visit(x, page))),
      card("Starts with", [
        ["Entrypoint", line(c.Entrypoint)], ["Command", line(c.Cmd)], ["User", c.User], ["Folder", c.WorkingDir],
        ["Ports", Object.keys(c.ExposedPorts ?? {})], ["Volumes", Object.keys(c.Volumes ?? {})],
      ]),
      fold("Environment", (c.Env ?? []).map((v) => [v.slice(0, v.indexOf("=")), v.slice(v.indexOf("=") + 1)])),
      fold("Labels", Object.entries(c.Labels ?? {})),
    ];
  }), layers],
  nothing: (page) => empty("package", "No images", "An image is what a container starts from.",
    button("Pull Image", () => pullImage(page), { kind: "primary" })),
};
