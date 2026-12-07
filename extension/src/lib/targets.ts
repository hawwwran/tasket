// The choices of who a task is for, in the order the plan gives: agents of the page's
// project, other agents, the project's pool, the backlog.

import type { AgentView } from "@/api/AgentView";
import type { NewTask } from "@/api/NewTask";
import type { Project } from "@/api/Project";
import type { Target } from "./messages";

export interface Choice {
  target: Target;
  label: string;
}

export function choices(agents: AgentView[], project: Project | null): Choice[] {
  const ours = (agent: AgentView) => project !== null && agent.project === project.name;
  const ordered = [...agents.filter(ours), ...agents.filter((agent) => !ours(agent))];
  const list: Choice[] = ordered.map((agent) => ({
    target: { kind: "agent", name: agent.name },
    label: agentLabel(agent, project),
  }));
  if (project) {
    list.push({ target: { kind: "pool" }, label: `Project pool: ${project.name}` });
  }
  list.push({ target: { kind: "backlog" }, label: "Backlog: nobody yet" });
  return list;
}

/** The remembered target while it is still on offer, else the first choice. */
export function preferred(list: Choice[], remembered: Target | null): Target {
  const kept = remembered && list.find((choice) => sameTarget(choice.target, remembered));
  return kept ? kept.target : list[0]!.target;
}

export function sameTarget(a: Target, b: Target): boolean {
  return a.kind === b.kind && (a.kind !== "agent" || a.name === (b as typeof a).name);
}

/** Who gets the task, and the project it is filed under. */
export function addressing(
  target: Target,
  agents: AgentView[],
  project: Project | null,
): Pick<NewTask, "assignee" | "project"> {
  switch (target.kind) {
    case "agent": {
      const agent = agents.find((candidate) => candidate.name === target.name);
      const name = project?.name ?? agent?.project ?? undefined;
      return { assignee: target.name, project: name };
    }
    case "pool":
      return { project: project?.name };
    case "backlog":
      return {};
  }
}

function agentLabel(agent: AgentView, project: Project | null): string {
  let label = agent.name;
  if (agent.note) {
    label += ` (${agent.note})`;
  }
  if (agent.project && agent.project !== project?.name) {
    label += ` in ${agent.project}`;
  }
  if (agent.paused) {
    label += ", paused";
  }
  return label;
}
