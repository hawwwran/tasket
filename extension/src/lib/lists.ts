// The rows the toolbar panel and the side panel list: a question that waits for the user,
// and a task with its state. A click on one opens its task in the side panel.

import type { Question } from "@/api/Question";
import type { Task } from "@/api/Task";
import { h } from "./dom";
import { icon } from "./icons";
import { CHIP, hue, statusWord } from "./status";
import { ago } from "./time";

export function tile(name: string | null, agent: number | null): HTMLElement {
  const letter = h("span", { className: "tile" }, (name ?? "?").slice(0, 1).toUpperCase());
  const color = hue(agent);
  if (color) letter.style.background = color;
  return letter;
}

/** "Paul asks on #14 Remove the ...", with the question under it. */
export function questionRow(question: Question, open: (task: number) => void): HTMLElement {
  const task = question.task;
  const who = task.assignee_name ?? "An agent";
  const about = task.kind === "question" ? "" : ` on #${task.id} ${task.title}`;
  const row = h(
    "button",
    { className: "row asks" },
    tile(task.assignee_name, task.assignee),
    h(
      "span",
      { className: "grow stack tight" },
      h(
        "span",
        { className: "line" },
        h("span", { className: "clip grow" }, h("strong", {}, `${who} asks`), about),
        h("span", { className: "muted small" }, ago(question.asked_at)),
      ),
      h("span", { className: "clip muted" }, question.text),
    ),
  );
  row.addEventListener("click", () => open(task.id));
  const item = h("li", {}, row);
  const page = question.anchor?.page;
  if (page) {
    // Where the question points, for one about another page than the one in view.
    const link = h("a", { className: "out", href: page, target: "_blank", rel: "noreferrer" });
    link.title = `Open ${page}`;
    link.append(icon("out", 14));
    item.append(link);
  }
  return item;
}

/** "#14 Remove the ..." with what is new on it and its state. */
export function taskRow(task: Task, open: (task: number) => void): HTMLElement {
  const row = h(
    "button",
    { className: "row" },
    h("span", { className: "clip grow", title: task.title }, `#${task.id} ${task.title}`),
    task.new_comments > 0 && h("span", { className: "chip work" }, `${task.new_comments} new`),
    h("span", { className: CHIP[task.status] }, statusWord(task)),
  );
  row.addEventListener("click", () => open(task.id));
  return h("li", {}, row);
}

export function section(heading: string, ...rows: HTMLElement[]): HTMLElement | null {
  if (rows.length === 0) return null;
  return h(
    "section",
    { className: "section stack" },
    h("h2", {}, heading),
    h("ul", { className: "rows" }, ...rows),
  );
}
