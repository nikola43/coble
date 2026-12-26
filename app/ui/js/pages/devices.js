import { invoke } from "../api.js";
import { wide } from "../list.js";
import { copyable, el, empty, failure, icon, round } from "../ui.js";

const hex = (n) => n.toString(16).padStart(4, "0");

export const devices = {
  id: "devices", title: "Devices", icon: "usb",
  mount(main) {
    const box = el("div.sheet", {});
    const { sub, end } = wide(this.title, main,
      el("p.notice", {}, icon("info"), "This is what is plugged into this Mac. Coble cannot hand USB devices to Linux yet, so nothing here can be used in a container or a machine."), box);
    const refresh = async () => {
      try {
        const list = await invoke("usb");
        sub.textContent = list.length ? `${list.length} connected` : "";
        box.replaceChildren(...(list.length ? list.map((d) => el("div.device", {},
          el("span.picture.on", {}, icon("usb")),
          el("div", {}, el("h3", {}, d.name), el("p", {}, d.vendor || "Unknown maker")),
          copyable(`${hex(d.vendor_id)}:${hex(d.product_id)}`)))
          : [empty("usb", "No USB devices", "Plug one in and look again.")]));
      } catch (error) {
        box.replaceChildren(failure(error, refresh));
      }
    };
    end.append(round("Look again", "refresh-cw", refresh));
    return { refresh };
  },
};
