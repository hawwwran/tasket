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
