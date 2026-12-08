// The toolbar panel: who the next task is for, the project of the site, the button that
// starts the picker, and the tasks filed from this page.

import { browser } from "#imports";
import type { Task } from "@/api/Task";
import { h, show } from "@/lib/dom";
import { ask, errorText, type Site } from "@/lib/messages";
import { sitePattern } from "@/lib/pins";
import { STATUS } from "@/lib/status";
import { choices, sameTarget } from "@/lib/targets";

const app = document.getElementById("app")!;

void main().catch((error: unknown) =>
  show(app, title(), h("p", { className: "error" }, errorText(error))),
);

async function main(): Promise<void> {
  const tab = await pageTab();
  if (!(await ask({ type: "status" })).paired) {
    const open = h("button", { className: "primary", textContent: "Pair with Tasket" });
    open.addEventListener("click", () => void browser.runtime.openOptionsPage());
    show(app, title(), h("p", {}, "This browser is not paired with Tasket yet."), open);
    return;
  }
  const url = tab.url ?? "";
  if (!tab.id || !/^https?:/.test(url)) {
    show(app, title(), h("p", { className: "muted" }, "Tasket picks elements on web pages only."));
    return;
  }
  const [site, tasks] = await Promise.all([
    ask({ type: "site", url }),
    ask({ type: "tasks", url }),
  ]);
  render(tab.id, url, site, tasks);
}

function render(tabId: number, url: string, site: Site, tasks: Task[]): void {
  const list = choices(site.agents, site.project);
  const target = h("select", { id: "target" });
  for (const [index, choice] of list.entries()) {
    const option = new Option(choice.label, String(index));
    option.selected = sameTarget(choice.target, site.target);
    target.append(option);
  }
  const problem = h("p", { className: "error", hidden: true });
  const fail = (error: unknown) => {
    problem.hidden = false;
    problem.textContent = errorText(error);
  };
  target.addEventListener("change", () => {
    const chosen = list[Number(target.value)];
    if (chosen) ask({ type: "choose", url, target: chosen.target }).catch(fail);
  });
  const pick = h("button", { className: "primary", textContent: "Pick element" });
  pick.addEventListener("click", async () => {
    pick.disabled = true;
    try {
      await ask({ type: "pick", tabId });
      window.close();
    } catch (error) {
      pick.disabled = false;
      fail(error);
    }
  });
  show(
    app,
    title(),
    site.project ? projectLine(url, site) : projectQuestion(url, site),
    h("label", {}, h("h2", {}, "For"), target),
    pick,
    pinSwitch(url, site, fail),
    problem,
    recent(tasks),
  );
}

/** Pins on this site: the open tasks filed from a page, as badges on it. */
function pinSwitch(url: string, site: Site, fail: (error: unknown) => void): HTMLElement {
  const box = h("input", { type: "checkbox", id: "pins", checked: site.pins });
  box.addEventListener("change", () => {
    if (!box.checked) {
      ask({ type: "pin-site", url, on: false }).catch(fail);
      return;
    }
    // Asked in the click, the only place Chrome asks the user for a site. The background
    // learns of the switch first, as the panel may close while Chrome asks; then of the
    // answer, which it also finds through `permissions.onAdded`.
    const granted = browser.permissions.request({ origins: [sitePattern(url)] });
    ask({ type: "pin-site", url, on: true }).catch(fail);
    const refused = (error?: unknown) => {
      box.checked = false;
      ask({ type: "pin-site", url, on: false }).catch(fail);
      if (error !== undefined) fail(error);
    };
    granted.then(
      (yes) => (yes ? ask({ type: "pin-site", url, on: true }).catch(fail) : refused()),
      refused,
    );
  });
  return h("label", { className: "check" }, box, "Show open tasks on this site");
}

/** The site's project; Change asks again, and the answer moves the site there. */
function projectLine(url: string, site: Site): HTMLElement {
  const change = h("button", { className: "link", textContent: "Change" });
  const line = h(
    "p",
    { className: "muted" },
    "Project: ",
    h("strong", {}, site.project!.name),
    " ",
    change,
  );
  change.addEventListener("click", () => line.replaceWith(projectQuestion(url, site)));
  return line;
}

/** Asked the first time a task is filed from a site the server maps to no project, and on Change. */
function projectQuestion(url: string, site: Site): HTMLElement {
  const NEW = "\u0000new";
  const select = h("select", { id: "project" });
  select.append(new Option("Choose...", ""));
  for (const project of site.projects) {
    const current = project.name === site.project?.name;
    select.append(new Option(project.name, project.name, current, current));
  }
  select.append(new Option("New project...", NEW));
  const name = h("input", { placeholder: "Project name", hidden: true });
  const save = h("button", { textContent: "Save" });
  const problem = h("p", { className: "error", hidden: true });
  select.addEventListener("change", () => {
    name.hidden = select.value !== NEW;
    if (!name.hidden) name.focus();
  });
  save.addEventListener("click", async () => {
    const project = select.value === NEW ? name.value.trim() : select.value;
    if (!project) return;
    save.disabled = true;
    try {
      await ask({ type: "map", url, project });
      await main();
    } catch (error) {
      save.disabled = false;
      problem.hidden = false;
      problem.textContent = errorText(error);
    }
  });
  const question: HTMLElement = h(
    "div",
    {},
    h("h2", {}, `Which project is ${new URL(url).host}?`),
    h("div", { className: "row" }, select, name, save),
    problem,
  );
  if (site.project) {
    const cancel = h("button", { className: "link", textContent: "Cancel" });
    cancel.addEventListener("click", () => question.replaceWith(projectLine(url, site)));
    question.append(cancel);
  }
  return question;
}

function recent(tasks: Task[]): HTMLElement | null {
  if (tasks.length === 0) {
    return null;
  }
  const items = tasks.map((task) =>
    h(
      "li",
      {},
      h("span", { title: task.title }, `#${task.id} ${task.title}`),
      h("span", {}, STATUS[task.status]),
    ),
  );
  return h("div", {}, h("h2", {}, "Filed from this page"), h("ul", {}, ...items));
}

function title(): HTMLElement {
  return h("h1", {}, "Tasket");
}

/**
 * The tab the panel is about: the active one, or the one `?tab=` names, which lets the
 * end-to-end test open the panel as a page of its own.
 */
async function pageTab(): Promise<{ id?: number; url?: string }> {
  const named = new URLSearchParams(location.search).get("tab");
  if (named) {
    return browser.tabs.get(Number(named));
  }
  const [active] = await browser.tabs.query({ active: true, currentWindow: true });
  if (!active) {
    throw new Error("No tab to pick on.");
  }
  return active;
}
