// Every image has a flag of its own, made from its name, like the signal flags of ships. The same
// image has the same flag everywhere, so a container, its image, its volume and its pod match.

const foam = "#f2faf8", ink = "#10333a", amber = "#ffc451", navy = "#24478f";
const PAIRS = [
  ["#149e93", foam], ["#3a7be0", foam], ["#ee6a4d", foam], [amber, ink], [navy, amber], ["#2f9e63", foam], ["#7c5cd6", foam],
  ["#dc4a74", foam], [foam, "#3a7be0"], [foam, "#ee6a4d"], [foam, "#149e93"], [amber, navy], ["#0e5a66", "#9fe3da"], ["#7c5cd6", amber],
];
/** What is drawn on a field of 24 by 24. */
const SHAPES = [
  "M12 0h12v24H12z", "M0 12h24v12H0z", "M8 0h8v24H8z", "M0 8h24v8H0z", "M24 0v24H0z",
  "M0 0h5l7 7 7-7h5v5l-7 7 7 7v5h-5l-7-7-7 7H0v-5l7-7-7-7z", "M9 0h6v9h9v6h-9v9H9v-9H0V9h9z",
  "M12 5.5a6.5 6.5 0 1 0 0 13a6.5 6.5 0 1 0 0-13z", "M7 7h10v10H7z", "M0 0h12v12H0zM12 12h12v12H12z",
  "M5 5h14v14H5zM9 9v6h6V9z", "M12 3l9 9-9 9-9-9z", "M0 0l14 12L0 24z", "M0 5h24v5H0zM0 15h24v5H0z",
  "M5 5h14v14H5z", "M7 0h5v9.5h12v5H12V24H7v-9.5H0v-5h7z",
];

/** "ghcr.io/owner/app:1.2" and "owner/app@sha256:…" are the same image in other versions. */
const family = (image) => image.replace(/@.*$/, "").replace(/:[^/]*$/, "").replace(/^[^/]*[.:][^/]*\//, "").replace(/^library\//, "");

/** @returns {{ field: string, charge: string, shape: string, colour: string }} `colour` is the one that stands out */
export function flagOf(image) {
  let h = 1256298; // with this start, 48 well-known images get 48 different flags
  for (const c of family(image)) h = Math.imul(h ^ c.codePointAt(0), 16777619);
  h = Math.imul(h ^ (h >>> 15), 2246822519);
  h = (h ^ (h >>> 13)) >>> 0;
  const [field, charge] = PAIRS[h % PAIRS.length];
  return { field, charge, shape: SHAPES[(h >>> 9) % SHAPES.length], colour: field === foam ? charge : field };
}
