import type { TaskStatus } from "@/api/TaskStatus";

/** A task's status in the words the panel and the pins show. */
export const STATUS: Record<TaskStatus, string> = {
  queued: "queued",
  in_progress: "in progress",
  blocked: "question for you",
  done: "done",
  cancelled: "cancelled",
};
