#!/usr/bin/env python3
"""report.py : bench/results.json (made by compare.py) -> docs/images/benchmark-{light,dark}.svg and the tables as Markdown.

usage: report.py [readme|plan]   without an argument only the pictures"""
import json, pathlib, statistics as st, sys
from html import escape

here = pathlib.Path(__file__).parent
data = json.loads((here / "results.json").read_text())
KUBE = "Kubernetes on in both: "
CHART = [  # label, key, unit
    ("Compose: web, cache and database", "compose up --wait: web, cache, database, ms", "ms"),
    ("New PostgreSQL until healthy", "article: PostgreSQL until healthy, ms", "ms"),
    ("Run a container", "run --rm alpine true, ms", "ms"),
    ("Command in a running container", "exec true, ms", "ms"),
    ("Memory at rest, with Kubernetes", KUBE + "memory with one nginx after 120 s, MB", "MB"),
    ("Unpack 20,000 files on the Mac", "a folder of the Mac: extract_20k, ms", "ms"),
    ("Read 20,000 files on the Mac", "a folder of the Mac: read_20k, ms", "ms"),
    ("Delete 40,000 files in a volume", "a volume: delete_40k, ms", "ms"),
    ("Write 1 GB to a volume", "a volume: write_1g, ms", "ms"),
    ("Start Node made for amd64", "start Node for amd64, ms", "ms"),
    ("PostgreSQL, 16 clients", "PostgreSQL, clients: 16, queries/s", "queries/s"),
    ("PostgreSQL, 1 client", "PostgreSQL, clients: 1, queries/s", "queries/s"),
]
CHART = [row for row in CHART if row[1] in data]
THEMES = {
    "light": dict(ink="#1f2328", dim="#59636e", line="#d1d9e0", bar="#0a7a81"),
    "dark": dict(ink="#f0f6fc", dim="#9198a1", line="#3d444d", bar="#3bcfc5"),
}


def median(key, engine):
    values = data.get(key, {}).get(engine)
    return st.median(values) if values else None


def number(v, key):
    if v is None:
        return "–"
    if key.endswith("/s") and "GB" not in key:
        return f"{v:,.0f}"
    return f"{v:.1f}" if "%" in key else f"{v:.2f}" if v < 10 else f"{v:,.0f}"


def share(key):
    """Coble's time, memory or time per request in % of OrbStack's: less is better."""
    a, b = median(key, "coble"), median(key, "orbstack")
    return 100 * (b / a if key.endswith("/s") else a / b)


def chart(theme):
    c, left, width, row, top = THEMES[theme], 250, 330, 34, 58
    most = max(130, *(share(k) for _, k, _ in CHART)) # % at the right end
    x = lambda percent: left + width * percent / most
    end = top + row * len(CHART)
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 860 {end + 14}" width="860" height="{end + 14}" role="img" font-family="-apple-system, BlinkMacSystemFont, \'Segoe UI\', \'Noto Sans\', Helvetica, Arial, sans-serif" font-size="13.5">',
        "<title>Coble compared with OrbStack: time and memory in percent of OrbStack's, shorter is better</title>",
        f'<text x="{x(100)}" y="20" text-anchor="middle" fill="{c["ink"]}" font-weight="600">OrbStack = 100 %</text>',
        f'<text x="{left}" y="20" fill="{c["dim"]}">shorter is better</text>',
        f'<text x="846" y="20" text-anchor="end" fill="{c["dim"]}">Coble / OrbStack</text>',
    ]
    for i, (label, key, unit) in enumerate(CHART):
        y, p = top + row * i, share(key)
        w = x(p) - left
        out += [
            f'<text x="{left - 14}" y="{y + 5}" text-anchor="end" fill="{c["ink"]}">{escape(label)}</text>',
            f'<path d="M{left} {y - 8}h{w - 4:.1f}a4 4 0 0 1 4 4v8a4 4 0 0 1-4 4h-{w - 4:.1f}z" fill="{c["bar"]}"/>',
            f'<text x="{x(p) + 9:.1f}" y="{y + 5}" fill="{c["ink"]}" font-weight="600">{p:.0f} %</text>',
            f'<text x="846" y="{y + 5}" text-anchor="end" fill="{c["dim"]}" style="font-variant-numeric:tabular-nums">{number(median(key, "coble"), key)} / {number(median(key, "orbstack"), key)} {unit}</text>',
        ]
    # The line has a gap where the number of a bar would lie on it.
    free = [i for i, (_, key, _) in enumerate(CHART) if not x(share(key)) < x(100) < x(share(key)) + 50]
    line = "".join(f"M{x(100):.1f} {top + row * i - row / 2:.0f}v{row}" for i in free)
    out.insert(5, f'<path d="M{x(100):.1f} 30v{top - row / 2 - 30:.0f}{line}" stroke="{c["dim"]}" stroke-width="1.5" stroke-dasharray="2 4"/>')
    out.insert(5, f'<path d="M{left} 30V{end - 12}" stroke="{c["line"]}"/>')
    return "\n".join(out + ["</svg>\n"])


def verdict(key):
    a, b = median(key, "coble"), median(key, "orbstack")
    if not a or not b:
        return ""
    if key.startswith("a ") and "k" in key and abs(a - b) <= 10:
        return "same"  # files.sh counts in steps of 10 ms
    r = 100 / share(key)
    return f"**{r:.1f}×**" if r > 1.05 else f"OrbStack {1 / r:.1f}×" if r < 0.95 else "same"


def table(rows):
    print("| | Coble | OrbStack | |\n|---|---:|---:|---|")
    for label, key in rows:
        print(f'| {label} | {number(median(key, "coble"), key)} | {number(median(key, "orbstack"), key)} | {verdict(key)} |')


images = here.parent / "docs/images"
images.mkdir(parents=True, exist_ok=True)
for theme in THEMES:
    (images / f"benchmark-{theme}.svg").write_text(chart(theme))
if sys.argv[1:] == ["readme"]:
    table([(f"{label}, {unit}", key) for label, key, unit in CHART])
elif sys.argv[1:] == ["plan"]:
    table([(key, key) for key in data])
