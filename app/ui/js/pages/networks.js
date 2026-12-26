import { act, filters, get } from "../api.js";
import { byName } from "../list.js";
import { card, fold, info, things } from "../tabs.js";
import { ago } from "../text.js";
import { copyable, dialog } from "../ui.js";
import { visit } from "./containers.js";

const BUILT_IN = { bridge: "Where containers go by default", host: "The engine’s own network", none: "No network at all" };

function row(n) {
  const subnets = (n.IPAM?.Config ?? []).map((c) => c.Subnet), built = n.Name in BUILT_IN;
  const why = built ? "Built into the engine" : undefined;
  return {
    key: n.Id, name: n.Name, detail: subnets.join(" · ") || BUILT_IN[n.Name] || n.Driver, sign: { icon: "network" }, tone: built ? "" : "on",
    state: BUILT_IN[n.Name] ?? (n.Internal ? "Without access to the internet" : "Reaches the internet"),
    buttons: (page) => [!built && { label: "Delete…", icon: "trash-2", run: () => remove(n, page) }],
    data: { ...n, subnets }, remove: (page) => !built && remove(n, page),
    actions: (page) => [{ label: `Delete ${n.Name}`, icon: "trash-2", disabled: built, why, run: () => remove(n, page) }],
  };
}

const remove = (n, page) => dialog({
  title: `Delete the network “${n.Name}”?`, text: "Containers must leave it first.", action: "Delete", danger: true,
  async run() {
    await act("DELETE", `/networks/${n.Id}`);
    await page.refresh();
  },
});

const create = (page) => dialog({
  title: "New Network", action: "Create",
  fields: [
    { id: "name", label: "Name", placeholder: "backend", required: true, hint: "Containers in it reach each other by name." },
    { id: "subnet", label: "Subnet", placeholder: "Chosen for you", hint: "For example 172.30.0.0/16." },
    { id: "internal", label: "Without access to the internet", kind: "check" },
  ],
  async run({ name, subnet, internal }) {
    const { Id } = await act("POST", "/networks/create", {
      Name: name, Driver: "bridge", Internal: internal, IPAM: subnet ? { Config: [{ Subnet: subnet }] } : undefined,
    });
    page.app.go("networks", Id);
  },
});

export const networks = {
  id: "networks", title: "Networks", icon: "network", kinds: ["network"],
  sorts: [{ id: "name", label: "Name", compare: byName }, { id: "new", label: "Newest first", compare: (a, b) => Date.parse(b.data.Created) - Date.parse(a.data.Created) }],
  add: { label: "New Network", run: create },
  async load() {
    const rows = (await get("/networks")).map(row);
    return [{ title: "Yours", rows: rows.filter((r) => r.tone) }, { title: "Built in", rows: rows.filter((r) => !r.tone) }];
  },
  subtitle: (groups) => `${groups.flatMap((g) => g.rows).length} in total`,
  tabs: () => [info(async ({ key, name }, page) => {
    const [n, inside] = await Promise.all([get(`/networks/${key}`), get(`/containers/json${filters({ network: [name] })}`)]);
    const address = (c) => n.Containers?.[c.Id]?.IPv4Address?.split("/")[0];
    return [
      card(null, [
        ["Subnet", (n.IPAM?.Config ?? []).map((c) => copyable(c.Subnet))],
        ["Gateway", (n.IPAM?.Config ?? []).filter((c) => c.Gateway).map((c) => copyable(c.Gateway))],
        ["ID", copyable(n.Id, n.Id.slice(0, 12))], ["Driver", n.Driver], ["Created", ago(n.Created)],
      ]),
      things("Containers in it", inside.map((c) => visit(c, page, address(c)))),
      fold("Labels", Object.entries(n.Labels ?? {})),
    ];
  })],
};
