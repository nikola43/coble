// The way to the engine. Requests go through the Rust side, which validates them.
import { bytes, imageRef } from "./text.js";

const { Channel } = window.__TAURI__.core;
export const { invoke } = window.__TAURI__.core;
export const listen = (name, fn) => window.__TAURI__.event.listen(name, (e) => fn(e.payload));

const asked = new Map();
/** Looks. Never wakes the engine and never keeps it awake. Asking twice at the same moment asks once. */
export function get(path) {
  if (!asked.has(path)) {
    asked.set(path, invoke("docker", { method: "GET", path, wake: false }));
    setTimeout(() => asked.delete(path));
  }
  return asked.get(path);
}
/** Does something the person asked for, so it may start the engine. */
export const act = (method, path, body) => invoke("docker", { method, path, body, wake: true });
export const exec = (container, ...cmd) => invoke("exec", { container, cmd });

export const query = (params) =>
  `?${new URLSearchParams(Object.entries(params).filter(([, v]) => v != null && v !== ""))}`;
export const filters = (f) => query({ filters: JSON.stringify(f) });

/**
 * A reply that keeps coming. Returns at once with the function that stops it.
 * `end` gets an error, or null when the engine simply finished.
 */
export function stream(method, path, { body, wake = false, out, err = out, end = () => {} }) {
  let live = true;
  const on = new Channel();
  on.onmessage = (m) => {
    if (!live) return;
    if ("out" in m) out(m.out);
    else if ("err" in m) err(m.err);
    else end(m.end);
  };
  const started = invoke("stream", { method, path, body, wake, on });
  started.catch((e) => live && end(e));
  return () => {
    live = false;
    started.then((id) => invoke("close", { id }), () => {});
  };
}

/** Feeds a stream of JSON documents, one per line, to `each`. */
export function jsonLines(each) {
  let rest = "";
  return (text) => {
    const lines = (rest + text).split("\n");
    rest = lines.pop();
    for (const line of lines) if (line.trim()) each(JSON.parse(line));
  };
}

/** @param {{progress(text: string, part?: number): void, signal: AbortSignal}} ui */
export function pull(name, { progress, signal }, platform) {
  const [fromImage, tag] = imageRef(name);
  return new Promise((resolve, reject) => {
    const layers = new Map();
    let failed = null;
    const out = jsonLines((m) => {
      failed ??= m.error ?? null;
      const { current, total } = m.progressDetail ?? {};
      if (m.id && total) layers.set(m.id, [current, total]);
      else if (layers.has(m.id) && /complete/i.test(m.status)) layers.get(m.id)[0] = layers.get(m.id)[1];
      const [got, all] = [...layers.values()].reduce((sum, l) => [sum[0] + l[0], sum[1] + l[1]], [0, 0]);
      if (!all) progress("Looking for the image…");
      else if (got < all) progress(`Downloading, ${bytes(got)} of ${bytes(all)}`, got / all);
      else progress("Unpacking…");
    });
    progress("Looking for the image…");
    const stop = stream("POST", `/images/create${query({ fromImage, tag, platform })}`, {
      wake: true,
      out,
      end: (e) => (e || failed ? reject(e || failed) : resolve()),
    });
    signal.addEventListener("abort", () => { stop(); reject("Cancelled"); });
  });
}
