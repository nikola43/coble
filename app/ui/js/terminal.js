// Terminals. xterm.js is only loaded when the first one opens.
import { act, invoke, query } from "./api.js";
import { button, el, empty, failure } from "./ui.js";

let library = null;
const load = () => library ??= Promise.all([
  import("../vendor/xterm.mjs"),
  import("../vendor/addon-fit.mjs"),
  new Promise((resolve, reject) => {
    document.head.append(el("link", { rel: "stylesheet", href: "vendor/xterm.css", onload: resolve, onerror: reject }));
  }),
]);

const dark = matchMedia("(prefers-color-scheme: dark)");
const theme = () => (dark.matches
  ? { background: "#10191c", foreground: "#e3ecec", cursor: "#3bcfc5", selectionBackground: "#3bcfc555", black: "#2b3235", red: "#f2777a", green: "#8fce7e", yellow: "#e8c26a", blue: "#78aef2", magenta: "#cf9bea", cyan: "#4fd1c7", white: "#cdd4d6", brightBlack: "#758085", brightRed: "#ff9b9d", brightGreen: "#aee59f", brightYellow: "#f6d98b", brightBlue: "#9cc6ff", brightMagenta: "#e0b8f5", brightCyan: "#7fe3da", brightWhite: "#ffffff" }
  : { background: "#fdfefe", foreground: "#11272c", cursor: "#0a7a81", selectionBackground: "#0a7a8140", black: "#1d2426", red: "#c0262d", green: "#2c7a1f", yellow: "#8a6100", blue: "#1f5fbf", magenta: "#8b3fae", cyan: "#0b7f86", white: "#6b7477", brightBlack: "#7a8386", brightRed: "#d9363e", brightGreen: "#378d29", brightYellow: "#9c6f00", brightBlue: "#2f73d8", brightMagenta: "#a04fc4", brightCyan: "#0e9299", brightWhite: "#3a4346" });

/**
 * Open shells by container. Changing tabs or pages only hides one, so what runs in it goes on. A
 * shell ends when the person leaves it, when its container stops, or with the window.
 */
const shells = new Map();

/** Kept from the first moment, so coming back while it starts does not start a second one. */
function start(container, user) {
  const shell = create(container, user);
  shells.set(container, shell);
  shell.catch(() => shells.delete(container));
  return shell;
}

async function create(container, user) {
  const [{ Terminal }, { FitAddon }] = await load();
  const term = new Terminal({
    fontFamily: "ui-monospace, 'SF Mono', Menlo, monospace", fontSize: 12, lineHeight: 1.15, theme: theme(),
    cursorBlink: !matchMedia("(prefers-reduced-motion: reduce)").matches, scrollback: 5000, macOptionIsMeta: true,
    screenReaderMode: false,
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  const node = el("div.terminal", {});
  const shell = { node, term, open: false, ended: null };
  let id = null;

  term.attachCustomKeyEventHandler((e) => {
    if (!e.metaKey || e.type !== "keydown") return true;
    // The menu's own Copy only knows about text that the page has selected.
    if (e.key === "c" && term.hasSelection()) navigator.clipboard.writeText(term.getSelection());
    else if (e.key === "k") term.clear();
    else return true;
    e.preventDefault();
    return false;
  });

  const { Channel } = window.__TAURI__.core;
  const on = new Channel();
  on.onmessage = (data) => {
    if (data === null) {
      shell.open = false;
      shells.delete(container);
      shell.ended?.();
    } else {
      term.write(data instanceof ArrayBuffer ? new Uint8Array(data) : Uint8Array.from(data));
    }
  };
  const session = await invoke("terminal", { container, user, on });
  id = session.id;
  shell.open = true;
  term.onData((keys) => invoke("type_keys", { id, keys }));
  // Mouse reports of programs like htop are bytes, not text.
  term.onBinary((keys) => invoke("type_keys", { id, keys }));
  term.onResize(({ cols: w, rows: h }) => act("POST", `/exec/${session.exec}/resize${query({ w, h })}`).catch(() => {}));
  shell.show = (body) => {
    body.append(node);
    if (!term.element) term.open(node);
    const resize = new ResizeObserver(() => fit.fit());
    resize.observe(node);
    const paint = () => { term.options.theme = theme(); };
    dark.addEventListener("change", paint);
    paint();
    // Someone who walks along the tabs with the arrow keys wants to stay on them.
    if (!document.activeElement.closest("[role=tablist]")) term.focus();
    return () => {
      resize.disconnect();
      dark.removeEventListener("change", paint);
      node.remove();
    };
  };
  return shell;
}

/**
 * @param target row => { container, user }, or null when it is not running
 * @param run (row, page) => starts it
 */
export const terminal = (target, run) => ({
  id: "terminal", title: "Terminal", needs: (row) => target(row)?.container,
  show(body, row, page) {
    const to = target(row);
    if (!to) {
      body.append(empty("square-terminal", "Not running", "Start it to open a terminal in it.",
        run && button("Start", () => run(row, page), { kind: "primary" })));
      return;
    }
    let hide = null, closed = false;
    const open = async () => {
      body.replaceChildren();
      try {
        const shell = await (shells.get(to.container) ?? start(to.container, to.user ?? ""));
        if (closed) return;
        shell.ended = () => {
          if (closed) return;
          body.append(el("div.ended", { role: "status" }, "The shell has ended.", button("Open Again", () => { hide?.(); open(); })));
        };
        hide = shell.show(body);
        if (!shell.open) shell.ended();
      } catch (error) {
        if (closed) return;
        const none = /no such file|not found in/i.test(error);
        body.replaceChildren(none
          ? empty("square-terminal", "No shell in here", "This image comes without /bin/sh, so there is nothing to open a terminal with.")
          : failure(error, open));
      }
    };
    open();
    return { close() { closed = true; hide?.(); } };
  },
});
