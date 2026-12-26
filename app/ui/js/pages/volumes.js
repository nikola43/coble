import { act, get } from "../api.js";
import { files } from "../files.js";
import { byName, removeUnused } from "../list.js";
import { card, fold, info, things } from "../tabs.js";
import { ago, bytes, plural } from "../text.js";
import { button, copyable, dialog, empty } from "../ui.js";
import { cloth, nameOf, visit } from "./containers.js";

const anonymous = (v) => "com.docker.volume.anonymous" in (v.Labels ?? {}) || /^[0-9a-f]{64}$/.test(v.Name);

function row(v, users) {
  const size = v.UsageData?.Size ?? -1, used = users.length > 0;
  const self = {
    key: v.Name, name: v.Name, title: anonymous(v) ? `Unnamed ${v.Name.slice(0, 12)}` : v.Name,
    detail: [size >= 0 && bytes(size), used && users.map(nameOf).join(", ")].filter(Boolean).join(" · "),
    // A volume belongs to what writes it, so it has the same flag.
    sign: used ? { flags: users.map(cloth) } : { icon: "hard-drive" }, tone: used ? "on" : "", data: { ...v, size, users },
    state: [size >= 0 && bytes(size), used ? `used by ${plural(users.length, "container")}` : "not used by any container"].filter(Boolean).join(", "),
    buttons: (page) => [{ label: "Delete…", icon: "trash-2", disabled: used, why: used ? "It is in use" : undefined, run: () => remove(v.Name, page) }],
    remove: (page) => !used && remove(v.Name, page),
    actions: (page) => [{
      label: `Delete ${v.Name}`, icon: "trash-2", disabled: used, run: () => remove(v.Name, page),
      why: used ? `Used by ${users.map(nameOf).join(", ")}` : undefined,
    }],
  };
  return self;
}

const remove = (name, page) => dialog({
  title: `Delete the volume “${name.length > 40 ? name.slice(0, 12) : name}”?`,
  text: "All the files in it are deleted for good.", action: "Delete", danger: true,
  async run() {
    await act("DELETE", `/volumes/${encodeURIComponent(name)}`);
    await page.refresh();
  },
});

const create = (page) => dialog({
  title: "New Volume", action: "Create", fields: [{ id: "name", label: "Name", placeholder: "database", required: true }],
  async run({ name }) {
    await act("POST", "/volumes/create", { Name: name });
    page.app.go("volumes", name);
  },
});

export const volumes = {
  id: "volumes", title: "Volumes", icon: "hard-drive", kinds: ["volume", "container"],
  sorts: [
    { id: "name", label: "Name", compare: byName },
    { id: "size", label: "Largest first", compare: (a, b) => b.data.size - a.data.size },
    { id: "new", label: "Newest first", compare: (a, b) => Date.parse(b.data.CreatedAt) - Date.parse(a.data.CreatedAt) },
  ],
  more: (page) => {
    const unused = page.groups.find((g) => g.title === "Unused")?.rows ?? [];
    return [{
      label: "Delete All Unused…", icon: "trash-2", danger: true, disabled: !unused.length,
      run: () => dialog({
        title: `Delete ${plural(unused.length, "unused volume")}?`,
        text: [`Frees ${bytes(unused.reduce((n, r) => n + Math.max(0, r.data.size), 0))}. The files in them are deleted for good:`, unused.map((r) => r.title).join(", ")],
        action: "Delete All", danger: true,
        run: () => removeUnused(page, unused, (r) => act("DELETE", `/volumes/${encodeURIComponent(r.key)}`)),
      }),
    }];
  },
  add: { label: "New Volume", run: create },
  async load() {
    // Sizes are only in here. The engine measures every volume for it, which takes it a moment.
    const [usage, containers] = await Promise.all([get("/system/df?type=volume&verbose=1"), get("/containers/json?all=1")]);
    const list = usage.VolumeUsage?.Items ?? usage.Volumes ?? [];
    const rows = list.map((v) => row(v, containers.filter((c) => c.Mounts.some((m) => m.Name === v.Name))));
    return [{ title: "In use", rows: rows.filter((r) => r.tone) }, { title: "Unused", rows: rows.filter((r) => !r.tone) }];
  },
  subtitle: (groups) => `${bytes(groups.flatMap((g) => g.rows).reduce((n, r) => n + Math.max(0, r.data.size), 0))} in total`,
  tabs: () => [
    info(async ({ name, data: v }, page) => [
      card(null, [
        ["Name", copyable(name)],
        ["Size", v.size < 0 ? "unknown" : bytes(v.size)],
        ["Created", ago(v.CreatedAt)],
        ["Driver", v.Driver && v.Driver !== "local" ? v.Driver : null],
      ]),
      things("Used by", v.users.map((c) => visit(c, page))),
      fold("Labels", Object.entries(v.Labels ?? {})),
    ]),
    files((r) => ({ root: `/var/lib/docker/volumes/${r.name}/_data`, name: r.title })),
  ],
  nothing: (page) => empty("hard-drive", "No volumes", "A volume keeps files when its container is deleted.",
    button("New Volume", () => create(page), { kind: "primary" })),
};
