// Kubernetes is k3s in one privileged container that uses the engine's own Docker. So an image
// that was built here can be used in a pod right away, and pods are ordinary containers.
import { act, exec, filters, get, invoke, pull, query, stream } from "../api.js";
import { byName } from "../list.js";
import { card, fold, info, logs } from "../tabs.js";
import { terminal } from "../terminal.js";
import { ago, plural, quote } from "../text.js";
import { button, copyable, dialog, el, empty } from "../ui.js";
import { link, openPort } from "./containers.js";

const NAME = "coble-kubernetes", LABEL = "dev.coble.kubernetes", IMAGE = "rancher/k3s:v1.37.4-k3s1";
const RECIPE = "3"; // counts up with every change of `recipe` below: a cluster gets it when it is turned on the next time
// Every pod has a container of this image. Docker looks its name up twice a second for each of them, because the kubelet
// asks for all containers. That takes longer the more platforms the name stands for, so here it is the one for this Mac.
const PAUSE = { repo: "rancher/mirrored-pause", tag: "3.10.2" };
const PAUSE_ID = "sha256:a433214620b407678934ebd69690a9ed6066247231eacfba181fab20dbc3dbf1";

const find = async () => (await get(`/containers/json${filters({ label: [LABEL] })}&all=1`))[0];

async function kubectl(id, ...args) {
  const { code, out, err } = await exec(id, "kubectl", ...args);
  if (code !== 0) throw new Error(err.trim() || out.trim() || `kubectl ended with code ${code}`);
  return out;
}

const list = async (id, kind) => JSON.parse(await kubectl(id, "get", kind, "-A", "-o", "json")).items;

// Every folder that the image declares as a volume has to be here. One that is missing becomes an
// unnamed volume, which pods do not see and which stays behind when the cluster is deleted.
const Binds = [
  "/var/lib/docker:/var/lib/docker", "/var/lib/kubelet:/var/lib/kubelet:rshared",
  ...["/var/lib/rancher/k3s", "/var/lib/cni", "/var/log"].map((d) => `${d}:${d}`),
  "/usr/libexec/coble/init:/bin/socat:ro", // for `kubectl port-forward`, see crates/agent/src/main.rs
];

const KUBELET_SOCKET = "/run/kubelet-docker.sock";

const recipe = (address) => ({
  Image: IMAGE, Labels: { [LABEL]: RECIPE },
  Cmd: ["server", "--docker", "--node-name", "coble", "--tls-san", address, "--disable", "traefik,metrics-server,gateway-api-crd",
    "--kubelet-arg=serialize-image-pulls=false",
    // On a full disk the kubelet would delete all images that no pod uses. Here those are Docker's.
    "--kubelet-arg=image-gc-high-threshold=100",
    // What only costs time and memory in a cluster of one node: a cache in front of a database in the same process,
    // a tunnel to the kubelet next door, and a second way to install charts, next to `helm`.
    "--kube-apiserver-arg=watch-cache=false", "--egress-selector-mode=disabled", "--disable-helm-controller"],
  HostConfig: {
    Privileged: true, NetworkMode: "host", PidMode: "host", CgroupnsMode: "host", Tmpfs: { "/run/k3s": "" },
    RestartPolicy: { Name: "unless-stopped" }, Binds,
    // Docker, with a memory for what the kubelet asks all the time: crates/agent/src/kubelet.rs
    Mounts: [{ Type: "bind", Source: KUBELET_SOCKET, Target: "/var/run/docker.sock" }],
  },
});

// The kubelet leaves its mounts behind, and nothing can be deleted below one.
const WIPE = `cut -d' ' -f2 /proc/mounts | grep '^/var/lib/kubelet/' | sort -r | xargs -r umount
rm -rf /var/lib/kubelet/* /var/lib/rancher/k3s/* /var/lib/cni/* /var/log/pods/* /var/log/containers/*`;

/** The cluster, its pods, which are containers next to it, and what both have written. */
export const removeCluster = (page) => dialog({
  title: "Delete the Kubernetes cluster?", action: "Delete", danger: true,
  text: "Everything in it is deleted for good: deployments, services, settings and the files of its volumes. Images stay. Turning Kubernetes on again starts an empty one.",
  async run(_, ui) {
    const all = (label) => act("GET", `/containers/json${filters({ label: [label] })}&all=1`);
    const erase = (id) => act("DELETE", `/containers/${id}?force=1&v=1`);
    ui.progress("Deleting…");
    const [cluster] = await all(LABEL);
    // The kubelet leaves the control group of its container, and that is where a forced delete
    // looks for what to kill. Asked to stop, it goes at once.
    if (cluster?.State === "running") await act("POST", `/containers/${cluster.Id}/stop`);
    await Promise.all((await all("io.kubernetes.pod.namespace")).map((c) => erase(c.Id)));
    if (cluster) {
      const { Id } = await act("POST", "/containers/create", {
        Image: cluster.ImageID, Entrypoint: ["/bin/sh", "-c"], Cmd: [WIPE], HostConfig: { Privileged: true, NetworkMode: "none", Binds },
      });
      try {
        await act("POST", `/containers/${Id}/start`);
        const { StatusCode } = await act("POST", `/containers/${Id}/wait`);
        if (StatusCode) throw new Error("Some files of the cluster could not be deleted. Restart the engine and try again.");
      } finally {
        await erase(Id);
      }
      await erase(cluster.Id);
    }
    await page.refresh();
  },
});

async function images(ui) {
  const has = (name, id) => act("GET", `/images/${name}/json`).then((i) => !id || i.Id === id, () => false);
  if (!await has(IMAGE)) await pull(IMAGE, ui);
  if (await has(`${PAUSE.repo}:${PAUSE.tag}`, PAUSE_ID)) return;
  await pull(`${PAUSE.repo}@${PAUSE_ID}`, ui);
  await act("POST", `/images/${PAUSE_ID}/tag${query(PAUSE)}`);
}

const turnOn = (page) => dialog({
  title: "Kubernetes", text: "Starts a small cluster with one node. It can use every image that is on this Mac.",
  action: "Turn On", now: true,
  async run(_, ui) {
    const { info } = page.app;
    let [cluster] = await act("GET", `/containers/json${filters({ label: [LABEL] })}&all=1`);
    // All that a cluster knows is in the folders above, so it can move to a new container.
    const old = cluster && cluster.State !== "running" && cluster.Labels[LABEL] !== RECIPE;
    const fresh = (!cluster || old) && await images(ui).then(() => true, (e) => {
      if (!cluster) throw e; // without a network the old container still works
    });
    if (fresh) {
      if (cluster) await act("DELETE", `/containers/${cluster.Id}?v=1`);
      cluster = await act("POST", `/containers/create?name=${NAME}`, recipe(info.address)).catch((e) => {
        throw e.message.includes(KUBELET_SOCKET) ? new Error("The engine is still running in an older version. Restart it and try again.") : e;
      });
    }
    const id = cluster.Id;
    ui.progress("Starting the cluster…");
    await act("POST", `/containers/${id}/start`);
    let known = !fresh;
    for (const from = Date.now(); ; await new Promise((r) => setTimeout(r, 700))) {
      if (ui.signal.aborted) return;
      const { State } = await get(`/containers/${id}/json`);
      if (!State.Running) throw new Error(`k3s stopped with code ${State.ExitCode}. Its log is on the Containers page.`);
      // The password of the node was in the old container. With another one it would be a stranger who uses the same name.
      known ||= await kubectl(id, "delete", "secret", "coble.node-password.k3s", "-n", "kube-system", "--ignore-not-found").then(() => true, () => false);
      const items = known ? await list(id, "nodes,serviceaccounts").catch(() => []) : [];
      // Without the account no pod can be created, and it comes a moment after the node.
      if (items.some((o) => o.status?.conditions?.some((c) => c.type === "Ready" && c.status === "True"))
        && items.some((o) => o.kind === "ServiceAccount" && o.metadata.namespace === "default")) break;
      if (Date.now() - from > 180_000) throw new Error("The cluster is taking too long. Look at the log of k3s on the Containers page.");
    }
    const config = (await exec(id, "cat", "/etc/rancher/k3s/k3s.yaml")).out
      .replace("https://127.0.0.1:6443", `https://${info.address}:6443`)
      .replaceAll(/(name|cluster|user|current-context): default/g, "$1: coble");
    await invoke("write_kubeconfig", { text: config });
    await page.refresh();
  },
});

const turnOff = (page) => dialog({
  title: "Turn off Kubernetes?", text: "Everything in the cluster stops. It starts again when you turn it back on.", action: "Turn Off",
  async run(_, ui) {
    ui.progress("Stopping…");
    const cluster = await find();
    if (cluster) await act("POST", `/containers/${cluster.Id}/stop?t=5`);
    // Pods are containers next to k3s, not inside it.
    const pods = await act("GET", `/containers/json${filters({ label: ["io.kubernetes.pod.namespace"] })}`);
    await Promise.all(pods.map((c) => act("POST", `/containers/${c.Id}/stop?t=3`)));
    await page.refresh();
  },
});

/** What both pages have in common: the switch, and hearing about changes. */
function base(kind) {
  let toggle = null, watched = null, stop = null;
  return {
    kinds: ["container"],
    more: (page) => [{ label: "Delete the Cluster…", icon: "trash-2", danger: true, disabled: !page.exists, run: () => removeCluster(page) }],
    head: (page) => {
      toggle = el("input", {
        type: "checkbox", switch: true, "aria-label": "Kubernetes", disabled: true,
        onchange: async () => {
          await (toggle.checked ? turnOn(page) : turnOff(page));
          await page.refresh();
        },
      });
      return el("label.switch", { title: "Turn Kubernetes on or off" }, toggle);
    },
    /** The cluster's container when it runs. */
    async cluster(page) {
      const found = await find(), on = found?.State === "running";
      toggle.disabled = false;
      toggle.checked = on;
      page.off = !on;
      page.exists = !!found;
      if (on && watched !== found.Id) {
        watched = found.Id;
        // Closing the stream ends `read`, which takes kubectl with it.
        const Cmd = ["sh", "-c", `(while :; do kubectl get ${kind} -A --watch-only -o name; sleep 2; done) 2>/dev/null & read x; kill 0`];
        const { Id } = await act("POST", `/containers/${found.Id}/exec`, { AttachStdin: true, AttachStdout: true, Cmd });
        if (watched !== found.Id) return found.Id; // the page was closed meanwhile
        let timer = 0;
        stop = stream("POST", `/exec/${Id}/start`, {
          body: { Detach: false, Tty: false },
          out() { clearTimeout(timer); timer = setTimeout(() => page.refresh(), 250); },
          end() { watched = null; },
        });
      }
      return on ? found.Id : null;
    },
    close() { stop?.(); stop = watched = null; },
    nothing: (page) => (page.off
      ? empty("boxes", "Kubernetes is off", "Turn it on to run a small cluster in the engine.", button("Turn On Kubernetes", () => turnOn(page), { kind: "primary" }))
      : null),
  };
}

/** What to do with a cluster that has nothing in it but its own parts. */
const example = (page, text, command) => {
  const own = page.groups.some((g) => !g.title.startsWith("kube-") && g.rows.some((r) => r.key !== "default/kubernetes"));
  return own || page.off || page.app.state !== "running" ? null : empty("boxes", "The cluster is ready", text, copyable(command),
    el("p", {}, "kubectl finds it after:"), copyable(`export KUBECONFIG=${quote(`${page.app.info.engineHome}/kubeconfig`)}`));
};

/** Namespaces of the person first, the cluster's own last. */
const spaces = (rows) => [...Map.groupBy(rows, (r) => r.data.metadata.namespace)]
  .sort(([a], [b]) => a.startsWith("kube-") - b.startsWith("kube-") || a.localeCompare(b))
  .map(([title, rows]) => ({ title, rows }));

function podRow(p) {
  const all = p.status.containerStatuses ?? [], ready = all.filter((c) => c.ready).length;
  const waits = all.map((c) => c.state?.waiting?.reason ?? (c.state?.terminated?.reason !== "Completed" && c.state?.terminated?.reason)).find(Boolean);
  const restarts = all.reduce((n, c) => n + c.restartCount, 0);
  const state = p.metadata.deletionTimestamp ? "Ending" : waits ?? p.status.phase;
  const good = state === "Running" && ready === all.length, over = state === "Succeeded" || state === "Completed";
  const { name, namespace } = p.metadata;
  const parts = all.filter((c) => c.containerID).map((c) => ({ id: c.containerID.split("://")[1], name: c.name, running: !!c.state?.running }));
  return {
    key: `${namespace}/${name}`, name, sign: { flags: p.spec.containers.map((c) => c.image), dot: true }, data: { ...p, state, parts },
    buttons: (page) => [{ label: "Delete…", icon: "trash-2", run: () => removePod(page, namespace, name) }],
    detail: [state, `${ready} of ${all.length || p.spec.containers.length} ready`, restarts && `restarted ${restarts}×`].filter(Boolean).join(" · "),
    tone: good ? "on" : over ? "" : /Pending|Creating|Initializing|Ending/.test(state) ? "warn" : state === "Running" ? "warn" : "bad",
    remove: (page) => removePod(page, namespace, name),
    actions: (page) => [{ label: `Delete ${name}`, icon: "trash-2", run: () => removePod(page, namespace, name) }],
  };
}

const removePod = (page, namespace, name) => dialog({
  title: `Delete the pod “${name}”?`, text: "If something like a deployment looks after it, a new one takes its place.", action: "Delete", danger: true,
  async run() {
    await kubectl((await find()).Id, "delete", "pod", "-n", namespace, name, "--wait=false");
    await page.refresh();
  },
});

const main = (r) => r.data.parts.find((c) => c.running)?.id ?? null;

export const pods = {
  id: "pods", title: "Pods", icon: "boxes", ...base("pods"),
  sorts: [{ id: "name", label: "Name", compare: byName }, { id: "new", label: "Newest first", compare: (a, b) => Date.parse(b.data.metadata.creationTimestamp) - Date.parse(a.data.metadata.creationTimestamp) }],
  async load(_, page) {
    const id = await this.cluster(page);
    return id ? spaces((await list(id, "pods")).map(podRow)) : [];
  },
  subtitle: (groups, page) => (page.off ? "off" : `${groups.flatMap((g) => g.rows).filter((r) => r.data.state === "Running").length} running`),
  tabs: () => [
    info(async ({ data: p }) => [
      card(null, [
        ["Problem", p.status.message ?? p.status.containerStatuses?.map((c) => c.state?.waiting?.message).find(Boolean)],
        ["Namespace", p.metadata.namespace], ["Address", p.status.podIP && copyable(p.status.podIP)],
        ["Started", p.status.startTime && ago(p.status.startTime)],
        ["Belongs to", p.metadata.ownerReferences?.map((o) => `${o.kind} ${o.name}`)],
        ["Service account", p.spec.serviceAccountName],
      ]),
      card("Containers", p.spec.containers.map((c) => [c.name, [c.image, ...(c.ports ?? []).map((x) => `${x.containerPort}/${(x.protocol ?? "TCP").toLowerCase()}`)]])),
      card("Conditions", (p.status.conditions ?? []).map((c) => [c.type.replace(/\B[A-Z]/g, (l) => ` ${l.toLowerCase()}`), c.status === "True" ? "yes" : c.message ?? "no"])),
      fold("Labels", Object.entries(p.metadata.labels ?? {})),
      fold("Annotations", Object.entries(p.metadata.annotations ?? {})),
    ], main),
    logs((r) => r.data.parts.map((c) => (r.data.parts.length > 1 ? c : { id: c.id, running: c.running }))),
    terminal((r) => main(r) && { container: main(r) }),
  ],
  hint: (page) => example(page, "Try a deployment:", "kubectl create deployment hello --image=nginx:alpine"),
};
{
  const { nothing } = pods;
  pods.nothing = (page) => nothing(page) ?? empty("boxes", "No pods", "The cluster runs, but nothing is in it.");
}

function serviceRow(s) {
  const { name, namespace } = s.metadata, { type } = s.spec;
  const ports = (s.spec.ports ?? []).map((p) => `${p.port}${p.nodePort ? ` → ${p.nodePort}` : ""}`).join(", ");
  // The node is the engine itself, so its address answers for node ports and load balancers.
  const open = type === "ClusterIP" ? [] : (s.spec.ports ?? []).filter((p) => p.protocol === "TCP").map((p) => (type === "LoadBalancer" ? p.port : p.nodePort)).filter(Boolean);
  return {
    key: `${namespace}/${name}`, name, sign: { icon: "waypoints" }, detail: [type, ports].filter(Boolean).join(" · "), tone: type === "ClusterIP" ? "" : "on", data: { ...s, open },
    state: { ClusterIP: "Only reachable inside the cluster", NodePort: "Reachable from this Mac", LoadBalancer: "Reachable from this Mac", ExternalName: `Another name for ${s.spec.externalName}` }[type],
    buttons: () => [open.length && { label: `Open :${open[0]}`, icon: "arrow-up-right", kind: "primary", run: () => openPort(open[0], true) }],
  };
}

export const services = {
  id: "services", title: "Services", icon: "waypoints", ...base("services"),
  sorts: [{ id: "name", label: "Name", compare: byName }],
  async load(_, page) {
    const id = await this.cluster(page);
    return id ? spaces((await list(id, "services")).map(serviceRow)) : [];
  },
  subtitle: (groups, page) => (page.off ? "off" : plural(groups.flatMap((g) => g.rows).length, "service")),
  tabs: () => [info(async ({ data: { spec, metadata, status, open } }) => {
    const reach = (p) => [p.port, p.nodePort].find((n) => open.includes(n));
    return [
      card(null, [
        ["Namespace", metadata.namespace], ["Type", spec.type], ["Address", spec.clusterIP && copyable(spec.clusterIP)],
        ["Outside", status?.loadBalancer?.ingress?.map((i) => copyable(i.ip ?? i.hostname))], ["Created", ago(metadata.creationTimestamp)],
      ]),
      card("Ports", (spec.ports ?? []).map((p) => [p.name ?? `${p.port}/${p.protocol.toLowerCase()}`, [
        `${p.port} → ${p.targetPort}`,
        reach(p) && link(`Open port ${reach(p)}`, () => openPort(reach(p), true)),
      ].filter(Boolean)])),
      card("Sends to pods with", Object.entries(spec.selector ?? {})),
      fold("Labels", Object.entries(metadata.labels ?? {})),
    ];
  })],
  hint: (page) => example(page, "Make a deployment reachable from this Mac:", "kubectl expose deployment hello --type=NodePort --port=80"),
};
{
  const { nothing } = services;
  services.nothing = (page) => nothing(page) ?? empty("waypoints", "No services", "A service gives pods one lasting address.");
}
