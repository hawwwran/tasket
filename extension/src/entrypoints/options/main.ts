// Pairing: the Tasket app (Integrations) or `tasket pair` shows the port and a code, and
// the user types both here. The server answers with a token of this extension's own.

import { h, show } from "@/lib/dom";
import { ask, errorText, type Status } from "@/lib/messages";

const DEFAULT_PORT = 7787;
const app = document.getElementById("app")!;

void ask({ type: "status" }).then(render, (error: unknown) =>
  show(app, h("p", { className: "error" }, errorText(error))),
);

function heading(text: string): HTMLElement {
  return h(
    "div",
    { className: "line" },
    h("img", { className: "logo", src: "/icon/48.png", alt: "" }),
    h("h1", {}, text),
  );
}

function render(status: Status): void {
  if (status.paired) {
    const forget = h("button", { textContent: "Forget this pairing" });
    const problem = h("p", { className: "error", hidden: true });
    forget.addEventListener("click", async () => {
      try {
        render(await ask({ type: "forget" }));
      } catch (error) {
        problem.hidden = false;
        problem.textContent = errorText(error);
      }
    });
    show(
      app,
      heading("Tasket"),
      h(
        "p",
        { className: "line" },
        h("span", { className: "chip done" }, "paired"),
        h("span", { id: "paired" }, `Paired with Tasket on port ${status.port}.`),
      ),
      h(
        "p",
        { className: "muted" },
        "Forgetting drops this browser's token. The app's Integrations lists the paired " +
          "browsers; to drop the token on the server too, run tasket pair --list, then " +
          "tasket pair --remove ID.",
      ),
      h("div", {}, forget),
      problem,
    );
    return;
  }
  const port = h("input", {
    id: "port",
    type: "number",
    min: "1",
    max: "65535",
    required: true,
    value: String(DEFAULT_PORT),
  });
  const code = h("input", {
    id: "code",
    placeholder: "1234-5678",
    autocomplete: "off",
    required: true,
  });
  const pair = h("button", { className: "primary wide all", type: "submit", textContent: "Pair" });
  const problem = h("p", { className: "error all", hidden: true });
  const form = h(
    "form",
    {},
    h("label", { className: "field" }, h("span", {}, "Port"), port),
    h("label", { className: "field" }, h("span", {}, "Code"), code),
    pair,
    problem,
  );
  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    pair.disabled = true;
    try {
      render(await ask({ type: "pair", port: Number(port.value), code: code.value }));
    } catch (error) {
      pair.disabled = false;
      problem.hidden = false;
      problem.textContent = errorText(error);
    }
  });
  show(
    app,
    heading("Pair with Tasket"),
    h(
      "p",
      { className: "muted" },
      "In the Tasket app, open Integrations and click Pair under Browser extension, or run ",
      h("kbd", {}, "tasket pair"),
      " in a terminal. Then type the port and the code it shows.",
    ),
    form,
  );
  code.focus();
}
