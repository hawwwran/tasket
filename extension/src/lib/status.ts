import type { Task } from "@/api/Task";
import type { TaskStatus } from "@/api/TaskStatus";

/** A task's status in the words the panel and the pins show. */
export const STATUS: Record<TaskStatus, string> = {
  queued: "queued",
  in_progress: "in progress",
  blocked: "question for you",
  done: "done",
  cancelled: "cancelled",
};

/** The chip's colour for each status, as the app's chips have it. */
export const CHIP: Record<TaskStatus, string> = {
  queued: "chip",
  in_progress: "chip work",
  blocked: "chip ask",
  done: "chip done",
  cancelled: "chip",
};

/**
 * Open again after it was done, through the user's comment: it keeps the time it was done
 * and its result until it is done again (tasket-types `Task::reopened`).
 */
export function reopened(task: Pick<Task, "status" | "finished_at">): boolean {
  return ["queued", "in_progress", "blocked"].includes(task.status) && task.finished_at !== null;
}

/** A task's state as the panels show it: a reopened one says so until an agent claims it. */
export function statusWord(task: Pick<Task, "status" | "finished_at">): string {
  return task.status === "queued" && reopened(task) ? "reopened" : STATUS[task.status];
}

/** The app's eight agent colours, by the agent's id. */
const HUES = [
  "#d9480f",
  "#0b7285",
  "#6741d9",
  "#c2255c",
  "#2b8a3e",
  "#1864ab",
  "#9c36b5",
  "#7a6200",
];

export function hue(agent: number | null | undefined): string | null {
  return agent ? HUES[(agent - 1) % HUES.length]! : null;
}
