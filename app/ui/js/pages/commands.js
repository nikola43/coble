import { wide } from "../list.js";
import { quote } from "../text.js";
import { copyable, el, icon } from "../ui.js";

const list = ({ cli, engineHome }) => [
  ["Coble", "power", [
    ["Use coble in a terminal", "Links the command that comes inside the app. Asks for your password once.", `sudo mkdir -p /usr/local/bin && sudo ln -sf ${quote(cli)} /usr/local/bin/coble`],
    ["See what it is doing", "State and memory. Looking never wakes the engine.", "coble status"],
    ["Start and stop", "It also starts by itself with the first docker command.", "coble up", "coble down"],
    ["Look inside", "A shell in the small Linux system that runs the containers.", "coble shell"],
    ["Settings", "For example { \"memory_mib\": 4096, \"cpus\": 4 }. Read when the engine starts.", `cd ${quote(engineHome)}; [ -e config.json ] || echo "{}" > config.json; open -e config.json`],
    ["Docker’s own settings", "For example { \"registry-mirrors\": [\"https://mirror.example\"] }. Read when the engine starts.", `cd ${quote(engineHome)}; [ -s daemon.json ] || echo "{}" > daemon.json; open -e daemon.json`],
  ]],
  ["Containers", "box", [
    ["Run a web server", "Then open localhost:8080.", "docker run -d --name web -p 8080:80 nginx"],
    ["Open it by its name", "Works on all of its ports, also those that are not published. macOS asks once whether the browser may use the local network.", "open http://web.coble.local"],
    ["Reach this Mac from a container", "Services on the Mac’s localhost are at host.docker.internal.", "docker run --rm alpine wget -qO- http://host.docker.internal:3000"],
    ["Serve a folder of this Mac", "Changes to the files show up at once.", "docker run -d -p 8080:80 -v \"$PWD\":/usr/share/nginx/html:ro nginx"],
    ["Open a shell in a container", "The same as the Terminal tab.", "docker exec -it web sh"],
    ["Follow a log", "Stop with Control-C.", "docker logs -f web"],
    ["Start a project", "In a folder with a compose.yaml.", "docker compose up -d"],
  ]],
  ["Images", "package", [
    ["Build an image", "It shows up under Images, and the build under Builds.", "docker build -t my-app ."],
    ["Run an Intel image", "Translated while it runs, so slower than arm64.", "docker run --rm --platform linux/amd64 alpine uname -m"],
    ["Find out what takes space", "Then delete what is unused on the Images and Volumes pages.", "docker system df"],
  ]],
  ["Kubernetes", "boxes", [
    ["Point kubectl at the cluster", "For this terminal only. Your own ~/.kube/config stays as it is.", `export KUBECONFIG=${quote(`${engineHome}/kubeconfig`)}`],
    ["List everything", "Turn the cluster on under Pods first.", "kubectl get pods,services -A"],
    ["Use an image you just built", "The cluster sees the same images. No registry needed.", "kubectl create deployment my-app --image=my-app"],
  ]],
];

const keys = [
  ["⌘ 1 – 0", "Go to a page"], ["⌘ N", "New container"], ["⌘ F", "Search in the list"], ["⌘ R", "Refresh"], ["⌃ ⌘ S", "Show or hide the sidebar"],
  ["↑ ↓", "Move in a list"], ["→ ←", "Open or close a project, reach the buttons of a row"], ["⌫", "Delete what is selected, after asking"], ["⌘ W", "Close the window. Containers go on, Coble stays in the menu bar"],
];

export const commands = {
  id: "commands", title: "Commands", icon: "square-terminal",
  mount(main, app) {
    const { sub } = wide(this.title, main, el("div.sheet", {},
      list(app.info).map(([title, picture, items]) => el("section", {},
        el("h2", {}, icon(picture), title),
        items.map(([name, text, ...lines]) => el("div.command", {}, el("h3", {}, name), el("p", {}, text), lines.map((l) => copyable(l)))))),
      el("section", {}, el("h2", {}, icon("info"), "Shortcuts in this window"),
        el("dl.keys", {}, keys.map(([k, text]) => el("div", {}, el("dt", {}, k), el("dd", {}, text)))))));
    sub.textContent = "For the terminal";
    return {};
  },
};
