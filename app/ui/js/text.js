// Everything that turns text into something else. No DOM in here, so `node --test` can check it.

const number = (n, digits) => new Intl.NumberFormat(undefined, { maximumFractionDigits: digits }).format(n);

/** Decimal units, like the rest of macOS. */
export function bytes(n) {
  if (!(n >= 0)) return "–";
  const units = ["B", "kB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 999.5 && i < units.length - 1) { n /= 1000; i++; }
  return `${number(n, i > 0 && n < 100 ? 1 : 0)} ${units[i]}`;
}

export const percent = (n) => `${number(n, n < 10 ? 1 : 0)} %`;

/** @param when anything Date takes, or seconds since 1970 */
export function ago(when, now = Date.now()) {
  const time = typeof when === "number" ? when * 1000 : Date.parse(when);
  if (!(time > 0)) return "never";
  const s = Math.max(0, (now - time) / 1000);
  if (s < 45) return "just now";
  for (const [unit, size, next] of [["minute", 60, 3570], ["hour", 3600, 84600], ["day", 86400, 2505600], ["month", 2629800, 31000000], ["year", 31557600, Infinity]]) {
    if (s < next) {
      const n = Math.max(1, Math.round(s / size));
      return `${n} ${unit}${n === 1 ? "" : "s"} ago`;
    }
  }
}

/** Docker's "Up 2 hours (healthy)" and "Exited (137) 3 days ago" in plain words. */
export function state(status) {
  const soft = (s) => s.replace(/^(About|Less)/, (w) => w.toLowerCase());
  const [, up, note] = /^Up (.+?)(?: \((.+)\))?$/.exec(status) ?? [];
  if (up) return note === "Paused" ? `Paused, started ${soft(up)} ago` : `Running for ${soft(up)}${note ? `, ${note.replace("health: ", "health check ")}` : ""}`;
  const [, code, when] = /^Exited \((\d+)\) (.+)$/.exec(status) ?? [];
  if (when) return `Stopped ${soft(when)}${+code ? ` with code ${code}` : ""}`;
  if (status.startsWith("Restarting")) return "Keeps stopping and is started again";
  return status === "Created" ? "Never started" : status;
}

/**
 * How well something answers what was typed, 0 for not at all. Every word has to be in it. The start
 * of the name counts most, then the start of a word in the name, then any other place.
 */
export function match(typed, name, more = "") {
  const inName = name.length, all = `${name} ${more}`.toLowerCase();
  let score = 1;
  for (const word of typed.toLowerCase().split(/\s+/).filter(Boolean)) {
    const at = all.indexOf(word);
    if (at < 0) return 0;
    score += at === 0 ? 4 : at >= inName ? 1 : /[a-z0-9]/.test(all[at - 1]) ? 2 : 3;
  }
  return score;
}

export function duration(ms) {
  const s = ms / 1000;
  if (s < 10) return `${number(s, 1)}s`;
  if (s < 60) return `${Math.round(s)}s`;
  const m = Math.floor(s / 60);
  return m < 60 ? `${m}m ${Math.floor(s % 60)}s` : `${Math.floor(m / 60)}h ${m % 60}m`;
}

export const plural = (n, one, many = `${one}s`) => `${number(n, 0)} ${n === 1 ? one : many}`;

export const both = (containers, machines) => [containers && plural(containers, "container"), machines && plural(machines, "machine")].filter(Boolean).join(" and ");

/** "nginx" → ["nginx", "latest"], "host:5000/a/b:1" → ["host:5000/a/b", "1"], digests stay whole. */
export function imageRef(text) {
  const ref = text.trim();
  if (!ref || /[\s\p{Cc}]/u.test(ref)) throw new Error("Write an image name, for example nginx or ghcr.io/owner/app:1.2");
  const at = ref.indexOf("@");
  if (at > 0) return [ref.slice(0, at), ref.slice(at + 1)];
  const colon = ref.indexOf(":", ref.lastIndexOf("/") + 1);
  return colon > 0 ? [ref.slice(0, colon), ref.slice(colon + 1) || "latest"] : [ref, "latest"];
}

/** Docker's `-p` notation, several separated by spaces, commas or new lines. */
export function ports(text) {
  const exposed = {}, bindings = {};
  for (const part of text.split(/[\s,]+/).filter(Boolean)) {
    const m = part.match(/^(?:(\d+\.\d+\.\d+\.\d+):)?(?:(\d+):)?(\d+)(?:\/(tcp|udp))?$/);
    const [, ip = "", host, inside, protocol = "tcp"] = m ?? [];
    if (!m || [host ?? 1, inside].some((p) => p < 1 || p > 65535)) {
      throw new Error(`“${part}” is not a port. Write 8080:80, or 8080:80/udp`);
    }
    const key = `${+inside}/${protocol}`;
    exposed[key] = {};
    (bindings[key] ??= []).push({ HostIp: ip, HostPort: String(+(host ?? inside)) });
  }
  return { exposed, bindings };
}

/** One `source:/target[:ro]` per line. `~` is the Mac's home folder. */
export function mounts(text, home) {
  return lines(text).map((line) => {
    const [source, target, mode, ...more] = line.replace(/^~(?=\/|:)/, home).split(":");
    if (!source || !target?.startsWith("/") || more.length || (mode && mode !== "ro" && mode !== "rw")) {
      throw new Error(`“${line}” is not a volume. Write name:/path or /Users/me/folder:/path`);
    }
    return [source, target, mode].filter(Boolean).join(":");
  });
}

export function env(text) {
  return lines(text).map((line) => {
    if (!/^[^\s=]+=/.test(line)) throw new Error(`“${line}” is not a variable. Write NAME=value`);
    return line;
  });
}

/** Makes a path safe to paste into a shell. */
export const quote = (text) => (/^[\w@%+=:,./-]+$/.test(text) ? text : `'${text.replaceAll("'", `'\\''`)}'`);

const lines = (text) => text.split("\n").map((l) => l.trim()).filter(Boolean);

/** Splits a command like a shell does, but only quotes and backslashes mean something. */
export function words(text) {
  const out = [];
  let word = null, quote = null;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && /["\\$`]/.test(text[i + 1])) word += text[++i];
      else word += c;
    } else if (c === "'" || c === '"') {
      quote = c;
      word ??= "";
    } else if (/\s/.test(c)) {
      if (word !== null) out.push(word);
      word = null;
    } else {
      word = (word ?? "") + (c === "\\" && i + 1 < text.length ? text[++i] : c);
    }
  }
  if (quote) throw new Error("A quote in the command is not closed");
  if (word !== null) out.push(word);
  return out;
}

/**
 * Splits a log line into runs of equal style. `style` carries colours over to the next line.
 * Every other control sequence is dropped.
 */
export function ansi(line, style) {
  // A progress bar redraws its line: what counts is what was drawn last.
  const text = line.replace(/\r+$/, "").replace(/^.*\r/s, "");
  const runs = [];
  const parts = text.split(/\x1b\[([\d;:]*)m|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-?]*[ -/]*[@-~]|\x1b[ -/]*[0-~]/);
  parts.forEach((part, i) => {
    if (i % 2) {
      if (part !== undefined) sgr(part, style);
      return;
    }
    const clean = part.replace(/[\x00-\x08\x0b-\x1f\x7f]/g, "");
    if (!clean) return;
    const look = [style.color != null && `c${style.color}`, style.bold && "bold", style.dim && "faint"].filter(Boolean).join(" ");
    if (runs.at(-1)?.look === look) runs.at(-1).text += clean;
    else runs.push({ text: clean, look });
  });
  return runs;
}

function sgr(codes, style) {
  const list = codes.split(/[;:]/).map(Number);
  for (let i = 0; i < list.length; i++) {
    const n = list[i];
    if (n === 0) style.color = style.bold = style.dim = null;
    else if (n === 1) style.bold = true;
    else if (n === 2) style.dim = true;
    else if (n === 22) style.bold = style.dim = null;
    else if (n === 39) style.color = null;
    else if (n >= 30 && n <= 37) style.color = n - 30;
    else if (n >= 90 && n <= 97) style.color = n - 82;
    else if (n === 38 || n === 48) {
      // 38;5;n and 38;2;r;g;b. Only the first sixteen have a colour of ours.
      const indexed = list[i + 1] === 5;
      if (indexed && n === 38) style.color = list[i + 2] < 16 ? list[i + 2] : null;
      i += indexed ? 2 : 4;
    }
  }
}
