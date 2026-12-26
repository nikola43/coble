import re,sys
src,out=sys.argv[1:3]
names="box package hard-drive layers hammer network boxes waypoints monitor activity square-terminal usb play square rotate-cw trash-2 ellipsis plus search chevron-right chevron-down copy check x circle-check circle-x triangle-alert loader-circle folder file file-symlink download external-link pause power moon panel-left arrow-down-to-line copy-plus cpu memory-stick link refresh-cw info ban".split()
sym=[]
for n in names:
    t=open(f"{src}/{n}.svg").read()
    inner=re.search(r"<svg[^>]*>(.*)</svg>",t,re.S).group(1)
    inner=re.sub(r"\s*\n\s*","",inner).replace(" />","/>")
    sym.append(f'    <symbol id="i-{n}" viewBox="0 0 24 24">{inner}</symbol>')
html=f'''<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="color-scheme" content="light dark">
  <title>Coble</title>
  <link rel="stylesheet" href="style.css">
  <script type="module" src="js/main.js"></script>
</head>
<body>
  <!-- Icons from Lucide, see vendor/LICENSE-lucide.txt -->
  <svg hidden aria-hidden="true">
{chr(10).join(sym)}
  </svg>
  <nav id="sidebar" aria-label="Sections"></nav>
  <main id="main"></main>
  <div id="toasts" aria-live="polite"></div>
</body>
</html>
'''
open(out,"w").write(html)
