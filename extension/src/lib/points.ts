// A question's points (plan, Phase 7c): what an agent asks the user to decide, each with
// its options. While the question is open they are a form, a card a point with a line for
// a note; afterwards they are a list to read. The picks go to the server as they are, and
// it writes them out as the words of the answer.

import type { Pick } from "@/api/Pick";
import type { Point } from "@/api/Point";
import { h, show } from "./dom";

/** The longest note the server takes on a point (`MAX_NOTE` in tasket-types). */
const MAX_NOTE = 2000;

interface Card {
  options: HTMLInputElement[];
  note: HTMLInputElement;
  /** The one option picked where the point takes one: a click on it takes the pick back. */
  chosen: number | null;
}

function letter(option: number): string {
  return String.fromCharCode(97 + (option % 26));
}

function words(point: Point, option: number): HTMLElement {
  const choice = point.options[option]!;
  return h(
    "span",
    { className: "stack tight grow" },
    h(
      "span",
      { className: "said-option" },
      choice.text,
      point.recommended.includes(option) && h("span", { className: "chip work" }, "recommended"),
    ),
    choice.why?.trim() && h("span", { className: "muted small" }, choice.why),
  );
}

/** The points of a question that is not open any more, to read. */
export function listed(points: Point[]): HTMLElement {
  const list = h("div", { className: "points listed stack" });
  points.forEach((point, at) => {
    const options = h("div", { className: "stack tight" });
    point.options.forEach((_, option) => {
      options.append(
        h("div", { className: "option" }, h("span", { className: "muted" }, `${letter(option)})`), words(point, option)),
      );
    });
    list.append(
      h("div", { className: "stack tight" }, h("div", { className: "asked" }, `${at + 1}. ${point.ask}`), options),
    );
  });
  return list;
}

/** The form of the question a task waits on, kept while the task's view is redrawn. */
export class PointsForm {
  readonly element = h("section", { className: "section points stack", hidden: true });
  /**
   * The question the form is for: the comment that asks it, or the task's own. Picks for
   * another are dropped.
   */
  private asked: number | "own" | null = null;
  private cards: Card[] = [];
  private points: Point[] = [];

  /** `changed` is told when a pick or a note changes what can be sent. */
  constructor(private readonly changed: () => void) {}

  /** Makes the form the one for the question `asked` with these points; none hides it. */
  fit(asked: number | "own" | null, points: Point[]): void {
    if (asked === this.asked) return;
    this.asked = asked;
    this.points = points;
    this.cards = [];
    this.element.hidden = asked === null;
    if (asked === null) {
      show(this.element);
      return;
    }
    const count = points.length === 1 ? "1 point to decide" : `${points.length} points to decide`;
    const head = h("div", { className: "line" }, h("span", { className: "count small grow" }, count));
    if (points.some((point) => point.recommended.length > 0)) {
      const take = h("button", { className: "small", textContent: "Take the recommended" });
      take.addEventListener("click", () => this.takeRecommended());
      head.append(take);
    }
    show(this.element, head, ...points.map((point, at) => this.card(point, at)));
  }

  private card(point: Point, at: number): HTMLElement {
    const card: Card = {
      options: [],
      chosen: null,
      note: h("input", {
        type: "text",
        placeholder: "A note on this point",
        maxLength: MAX_NOTE,
        ariaLabel: `A note on point ${at + 1}`,
      }),
    };
    card.note.addEventListener("input", () => this.changed());
    const options = h("div", { className: "stack tight" });
    point.options.forEach((_, option) => {
      const input = h("input", {
        type: point.many ? "checkbox" : "radio",
        name: `point-${at}`,
      });
      input.addEventListener("click", () => {
        // A radio alone cannot be taken back: a click on the picked one does that.
        if (!point.many && card.chosen === option) input.checked = false;
        card.chosen = input.checked ? option : null;
        this.changed();
      });
      card.options.push(input);
      options.append(h("label", { className: "option" }, input, words(point, option)));
    });
    this.cards.push(card);
    return h(
      "div",
      { className: "card stack", role: "group", ariaLabel: point.ask },
      h(
        "div",
        { className: "asked" },
        `${at + 1}. ${point.ask}`,
        point.many && h("span", { className: "muted small any" }, "Pick any number"),
      ),
      options,
      card.note,
    );
  }

  private takeRecommended(): void {
    this.points.forEach((point, at) => {
      if (point.recommended.length === 0) return;
      const card = this.cards[at]!;
      card.options.forEach((input, option) => {
        input.checked = point.recommended.includes(option);
      });
      card.chosen = point.recommended[0] ?? null;
    });
    this.changed();
  }

  /** The points decided, as the server takes them. */
  picks(): Pick[] {
    return this.cards
      .map((card, point) => ({
        point,
        options: card.options.flatMap((input, option) => (input.checked ? [option] : [])),
        note: card.note.value.trim(),
      }))
      .filter((pick) => pick.options.length > 0 || pick.note !== "");
  }

  /** Whether a question's points are in view to pick in. */
  get picking(): boolean {
    return this.asked !== null;
  }

  /** The comment that asks the question the picks are on; none for a question of its own. */
  get question(): number | null {
    return typeof this.asked === "number" ? this.asked : null;
  }

  /** How many points have neither a pick nor a note yet. */
  get left(): number {
    return this.cards.length - this.picks().length;
  }

  /** Nothing is picked or noted: an answer in words alone leaves the form so. */
  get untouched(): boolean {
    return this.picks().length === 0;
  }

  /** While the answer is on its way the form stays as it was sent. */
  set busy(held: boolean) {
    for (const control of this.element.querySelectorAll<HTMLInputElement | HTMLButtonElement>(
      "input, button",
    )) {
      control.disabled = held;
    }
  }
}
