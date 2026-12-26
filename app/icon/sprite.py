"""The pictures in ui/index.html. usage: sprite.py <folder with Lucide's svg files>. What is not in it stays as it is."""
import pathlib, re, sys

names = """arrow-down-to-line arrow-up-right ban box boxes brush-cleaning check chevron-down chevron-right circle-check circle-x copy
copy-plus corner-down-left cpu download external-link ellipsis file file-symlink folder hammer hard-drive info layers layout-dashboard
loader-circle memory-stick monitor moon network package panel-left pause play plus power refresh-cw rotate-cw search settings square
square-terminal trash-2 triangle-alert usb waypoints x""".split()
page = pathlib.Path(__file__).parent.parent / "ui/index.html"
old = dict(re.findall(r'(?m)^ *<symbol id="i-(.+?)" viewBox="0 0 24 24">(.*)</symbol>$', page.read_text()))
icons = []
for name in names:
    file = pathlib.Path(sys.argv[1], f"{name}.svg")
    svg = file.read_text() if file.exists() else f"<svg>{old[name]}</svg>"
    inner = re.search(r"<svg[^>]*>(.*)</svg>", svg, re.S).group(1)
    inner = re.sub(r"\s*\n\s*", "", inner).replace(" />", "/>")
    icons.append(f'    <symbol id="i-{name}" viewBox="0 0 24 24">{inner}</symbol>\n')
text, n = re.subn(r"(<svg hidden[^>]*>\n).*?(  </svg>)", lambda m: m[1] + "".join(icons) + m[2], page.read_text(), flags=re.S)
assert n == 1
page.write_text(text)
