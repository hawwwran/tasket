// The toolbar panel: the button that starts the picker and who the task is for, the
// questions agents wait on the user for, the open tasks of this page, and the switches
// that show them on pages. A question or a task opens in the side panel, and so does the
// list of every task, closed ones included.

import { browser } from "#imports";
import type { Inbox } from "@/api/Inbox";
import type { Task } from "@/api/Task";
import { h, show } from "@/lib/dom";
import { icon } from "@/lib/icons";
import { questionRow, section, taskRow } from "@/lib/lists";
import { ask, errorText, type Site, type Status } from "@/lib/messages";
import { openPanel } from "@/lib/panel";
import { sitePattern } from "@/lib/pins";
import { choices, sameTarget } from "@/lib/targets";

const app = document.getElementById("app")!;

interface Tab {
  id?: number;
  url?: string;
  windowId?: number;
}

void main().catch((error: unknown) =>
  show(app, bar(), h("p", { className: "section error" }, errorText(error))),
);

async function main(): Promise<void> {
  const tab = await pageTab();
  const status = await ask({ type: "status" });
  if (!status.paired) {
    const open = h("button", { className: "primary wide", textContent: "Pair with Tasket" });
    open.addEventListener("click", () => void browser.runtime.openOptionsPage());
    show(
      app,
      bar(),
      h(
        "section",
        { className: "section stack" },
        h("p", {}, "This browser is not paired with Tasket yet."),
        open,
      ),
    );
    return;
  }
  const url = tab.url ?? "";
  const web = tab.id !== undefined && /^https?:/.test(url);
  const [inbox, site, tasks] = await Promise.all([
    ask({ type: "inbox" }),
    web ? ask({ type: "site", url }) : null,
    web ? ask({ type: "tasks", url }) : [],
  ]);
  render(tab, status, inbox, site, tasks);
}

function render(tab: Tab, status: Status, inbox: Inbox, site: Site | null, tasks: Task[]): void {
  const problem = h("p", { className: "section error", hidden: true });
  const fail = (error: unknown) => {
    problem.hidden = false;
    problem.textContent = errorText(error);
  };
  // In the click itself: Chrome opens the side panel only for the user's own gesture.
  const open = (task: number) => {
    if (tab.windowId !== undefined) openPanel(tab.windowId);
    ask({ type: "show-task", task }).then(() => {
      // Opened as a page of its own, by the end-to-end test, the panel stays.
      if (!new URLSearchParams(location.search).has("tab")) window.close();
    }, fail);
  };
  const here = new Set(tasks.map((task) => task.id));
  const elsewhere = inbox.unseen.filter((task) => !here.has(task.id));
  show(
    app,
    bar(tab, fail),
    site && tab.id !== undefined
      ? picking(tab.id, tab.url!, site, fail)
      : h(
          "p",
          { className: "section muted" },
          "Tasket picks elements on web pages. Open one to file a task from it.",
        ),
    problem,
    section(
      "Questions for you",
      ...inbox.questions.map((question) => questionRow(question, open)),
    ),
    section("On this page", ...tasks.map((task) => taskRow(task, open))),
    section("New comments", ...elsewhere.map((task) => taskRow(task, open))),
    // Both switches are about what pages show: on a tab Tasket cannot work on, neither has
    // a page to show it on, and the hide switch would read as hiding nothing.
    site &&
      h(
        "section",
        { className: "section stack" },
        pinSwitch(tab.url!, site, fail),
        hideSwitch(status, fail),
      ),
  );
}

/** The site's project, who the next task is for, and the button that starts the picker. */
function picking(
  tabId: number,
  url: string,
  site: Site,
  fail: (error: unknown) => void,
): HTMLElement {
  const list = choices(site.agents, site.project);
  const target = h("select", { id: "target" });
  for (const [index, choice] of list.entries()) {
    const option = new Option(choice.label, String(index));
    option.selected = sameTarget(choice.target, site.target);
    target.append(option);
  }
  target.addEventListener("change", () => {
    const chosen = list[Number(target.value)];
    if (chosen) ask({ type: "choose", url, target: chosen.target }).catch(fail);
  });
  const pick = h("button", { className: "primary wide", textContent: "Pick element" });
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
  return h(
    "section",
    { className: "section stack" },
    site.project ? projectLine(url, site) : projectQuestion(url, site),
    h("label", { className: "field" }, h("span", {}, "For"), target),
    pick,
  );
}

/** Pins and notes on this site: its open tasks and the questions about its elements. */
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
  return h(
    "label",
    { className: "switch" },
    h("span", {}, "Show tasks and questions on this site"),
    box,
  );
}

/** Every site's pins and notes hidden at once; the toolbar count stays. */
function hideSwitch(status: Status, fail: (error: unknown) => void): HTMLElement {
  const box = h("input", { type: "checkbox", id: "hidden", checked: status.hidden });
  box.addEventListener("change", () => {
    ask({ type: "hide", on: box.checked }).catch(fail);
  });
  const label = h("span", {}, "Hide them on every site ");
  void shortcut().then((keys) => {
    if (keys) label.append(h("kbd", {}, keys));
  });
  return h("label", { className: "switch" }, label, box);
}

/** The keys the user has for the hide switch, if any. */
async function shortcut(): Promise<string | undefined> {
  const commands = await browser.commands.getAll();
  return commands.find((command) => command.name === "toggle-overlays")?.shortcut || undefined;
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
    { className: "stack tight" },
    h("h2", {}, `Which project is ${new URL(url).host}?`),
    h("div", { className: "line" }, select, name, save),
    problem,
  );
  if (site.project) {
    const cancel = h("button", { className: "link", textContent: "Cancel" });
    cancel.addEventListener("click", () => question.replaceWith(projectLine(url, site)));
    question.append(h("div", {}, cancel));
  }
  return question;
}

/** With a tab, a button that opens the side panel on the list of every task. */
function bar(tab?: Tab, fail?: (error: unknown) => void): HTMLElement {
  const options = h("button", { className: "ghost", title: "Options" });
  options.append(icon("options"));
  options.addEventListener("click", () => void browser.runtime.openOptionsPage());
  const windowId = tab?.windowId;
  let panel: HTMLElement | null = null;
  if (windowId !== undefined) {
    panel = h("button", {
      className: "ghost",
      id: "open-panel",
      title: "All tasks, questions and news, in the side panel",
    });
    panel.append(icon("panel"));
    panel.addEventListener("click", () => {
      // In the click itself, as for a task: Chrome opens the panel only then.
      openPanel(windowId);
      ask({ type: "show-task", task: null }).then(() => {
        if (!new URLSearchParams(location.search).has("tab")) window.close();
      }, fail);
    });
  }
  return h(
    "header",
    { className: "section bar line" },
    h("img", { className: "logo", src: "/icon/48.png", alt: "" }),
    h("h1", { className: "grow" }, "Tasket"),
    panel,
    options,
  );
}

/**
 * The tab the panel is about: the active one, or the one `?tab=` names, which lets the
 * end-to-end test open the panel as a page of its own.
 */
async function pageTab(): Promise<Tab> {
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
