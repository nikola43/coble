#!/bin/bash
# shots.sh [light|dark ...] : takes the README's pictures of the app, showing what demo.sh made, into shots/. Brings the window to the front, because
# macOS draws the switches and buttons of other windows in grey. The screen has to be unlocked.
S=$(cd "$(dirname "$0")" && pwd); js() { "$S/app.sh" js "$1"; }
shot() { osascript -e "tell application \"System Events\" to set frontmost of (first process whose unix id is $pid) to true" >/dev/null; sleep .4; screencapture -x -o -l "$id" "$S/shots/$1-$theme.png" && echo "$S/shots/$1-$theme.png"; }
for theme in "${@:-light dark}"; do for theme in $theme; do
  "$S/app.sh" stop; [ $theme = light ] && q=YES || q=NO; "$S/app.sh" start -NSRequiresAquaSystemAppearance $q -AppleInterfaceStyle "$([ $theme = dark ] && echo Dark)"
  pid=$(pgrep -f "$S/CobleTest.app/Contents/MacOS/coble-app" | head -1); id=$("$S/windows" "Coble Test" | awk '$2==0 && $9=="Coble" {print $1; exit}')
  osascript -e "tell application \"System Events\" to set size of window 1 of (first process whose unix id is $pid) to {1240, 800}" >/dev/null
  js "$(cat "$S/steps.js"); document.documentElement.style.pointerEvents = 'none'; window.see = async (page, name, tabName) => { await nav(page); if (name) { const it = () => [...document.querySelectorAll('.row')].find((r) => r.querySelector('.name').textContent.startsWith(name)); await until(it); it().click(); await wait(400); } if (tabName) await tab(tabName); }; return ''"
  js "await see('containers', 'api'); document.activeElement?.blur(); await wait(${WAIT:-26000}); return ''"; shot containers
  js "await tab('Logs'); await wait(900); return ''"; shot logs
  js "await see('overview'); await wait(${WAIT:-26000}); return ''"; shot overview
  js "await see('pods', 'storefront'); await wait(9000); return ''"; shot kubernetes
  js "await see('volumes', 'harbour-shop_uploads', 'Files'); await wait(800); return ''"; shot files
  js "await see('machines', 'workbench', 'Terminal'); await wait(1500); await type('clear; head -2 /etc/os-release; systemctl is-system-running; systemctl list-units --type=service --state=running --no-legend | head -5\n'); await wait(1800); return ''"; shot machine
  js "await see('images', 'harbour-shop-api', 'Layers'); await wait(500); return ''"; shot images
  js "await see('containers', 'db'); return ''"; "$S/app.sh" menu search; sleep .5; js "const i=document.querySelector('dialog input, .palette input'); if(i){ i.value='sto'; i.dispatchEvent(new Event('input',{bubbles:true})); } await wait(500); return ''"; shot search
  "$S/app.sh" stop
done; done
