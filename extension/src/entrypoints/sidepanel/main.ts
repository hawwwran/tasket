// The side panel (plan, Phase 7): a task beside the page it is about, with its state, its
// discussion as a chat and a box to answer in. With no task chosen it lists what waits for the
// user and every open task, and the latest closed ones on request. The toolbar panel and
// a click on a pin or note choose the task; the panel follows it while it is in view. A
// toolbar above starts the picker on the page in view, and a task's selector outlines its
// element there.

import { browser } from "#imports";
import type { Attachment } from "@/api/Attachment";
import type { Author } from "@/api/Author";
import type { Comment } from "@/api/Comment";
import type { Inbox } from "@/api/Inbox";
import type { TaskDetail } from "@/api/TaskDetail";
import { sizeText, Tray } from "@/lib/attach";
import { h, show } from "@/lib/dom";
import { icon } from "@/lib/icons";
import { listed, PointsForm } from "@/lib/points";
import { questionRow, section, taskRow, tile } from "@/lib/lists";
import { ask, errorText, Missing, type AllTasks } from "@/lib/messages";
import { onShownTask, setShownTask, shownTask } from "@/lib/settings";
import { CHIP, hue, reopened, statusWord } from "@/lib/status";
import { ago } from "@/lib/time";

const EVERY = 2000;
const app = document.getElementById("app")!;

/** What is in view: the list, or a task with what the user is writing under it. */
let view: List | TaskView | null = null;

interface View {
  refresh(): Promise<void>;
}

async function start(): Promise<void> {
  // `?task=` lets the end-to-end test open a task as a page of its own.
  const named = new URLSearchParams(location.search).get("task");
  choose(named ? Number(named) : await shownTask());
  onShownTask(choose);
  document.addEventListener("visibilitychange", () => void view?.refresh());
  // Files dropped anywhere on the panel go to the open task's box. Without a task there is
  // no box, and Chrome would open a dropped file in the panel's place.
  for (const type of ["dragover", "drop"] as const) {
    document.addEventListener(type, (event) => {
      if (view instanceof TaskView) view.dragged(event);
      else if (event.dataTransfer?.types.includes("Files")) {
        event.preventDefault();
        event.dataTransfer.dropEffect = "none";
      }
    });
  }
  setInterval(() => {
    if (document.visibilityState === "visible") void view?.refresh();
  }, EVERY);
}

function choose(task: number | null): void {
  if (view instanceof TaskView && view.id === task) return;
  view = task === null ? new List() : new TaskView(task);
  void view.refresh();
}

function open(task: number | null): void {
  void setShownTask(task);
  choose(task);
}

function bar(...actions: HTMLElement[]): HTMLElement {
  return h(
    "header",
    { className: "section bar line" },
    h("img", { className: "logo", src: "/icon/48.png", alt: "" }),
    h("h1", { className: "grow" }, "Tasket"),
    ...actions,
  );
}

/** Above the header: what acts on the page in view, without opening the toolbar panel. */
function toolbar(): HTMLElement {
  const problem = h("p", { className: "error small", hidden: true });
  const pick = h("button", {
    className: "ghost",
    id: "pick",
    title: "Pick an element on the page",
  });
  pick.append(icon("pick"));
  pick.addEventListener("click", async () => {
    problem.hidden = true;
    try {
      await ask({ type: "pick", tabId: await pageTab() });
    } catch (error) {
      problem.hidden = false;
      problem.textContent = errorText(error);
    }
  });
  return h(
    "div",
    { className: "section tools stack tight" },
    h("div", { className: "line" }, pick),
    problem,
  );
}

/** The tab in view beside the panel. The panel learns its id, not its address. */
async function pageTab(): Promise<number> {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  if (tab?.id === undefined) throw new Error("No tab to work on.");
  return tab.id;
}

/** The tab the marker outlines on, where a hide goes, whichever tab is in view by then. */
let markedTab: number | null = null;
/** Below the marker's POINTED_FOR, which lets the outline go unless it is told again. */
const POINTED_AGAIN = 1000;

/**
 * Outlines the element on the page in view. Only the eye's click says why it cannot:
 * pointing at the line asks for nothing.
 */
async function showElement(element: string, scroll: boolean, note: HTMLElement): Promise<void> {
  try {
    const tabId = await pageTab();
    // Before asking: the pointer may leave before the answer comes.
    markedTab = tabId;
    const found = await ask({ type: "show-element", tabId, element, scroll });
    note.hidden = found;
    note.textContent = found ? "" : "Not on the page in view.";
  } catch (error) {
    if (!scroll) return;
    note.hidden = false;
    note.textContent = errorText(error);
  }
}

async function hideElement(): Promise<void> {
  if (markedTab === null) return;
  const tabId = markedTab;
  markedTab = null;
  // Nothing was shown where nothing could be reached.
  await ask({ type: "hide-element", tabId }).catch(() => undefined);
}

function failed(error: unknown): HTMLElement {
  return h("p", { className: "section error" }, errorText(error));
}

/** The list shows the latest closed tasks too. It stays so while a task is open. */
let showClosed = false;

class List implements View {
  private shown = "";

  async refresh(): Promise<void> {
    let inbox: Inbox;
    let tasks: AllTasks;
    try {
      if (!(await ask({ type: "status" })).paired) {
        this.draw("unpaired", () => show(app, toolbar(), bar(), unpaired()));
        return;
      }
      [inbox, tasks] = await Promise.all([
        ask({ type: "inbox" }),
        ask({ type: "all-tasks", closed: showClosed }),
      ]);
    } catch (error) {
      if (view === this) show(app, toolbar(), bar(), failed(error));
      this.shown = "";
      return;
    }
    // An answer for the switch's earlier setting, which a poll asked for before a click.
    if ((tasks.closed !== null) !== showClosed) return;
    // The ages on the rows change with the minute.
    const stamp = JSON.stringify([inbox, tasks]) + Math.floor(Date.now() / 60_000);
    this.draw(stamp, () => {
      // A task waiting for an answer is listed as the question; one with news is listed
      // with the others, marked, and only the rest under New comments.
      const asked = new Set(inbox.questions.map((question) => question.task.id));
      const openTasks = tasks.open.filter((task) => !asked.has(task.id));
      const listed = new Set([...openTasks, ...(tasks.closed ?? [])].map((task) => task.id));
      const elsewhere = inbox.unseen.filter((task) => !listed.has(task.id));
      const nothing = inbox.questions.length + elsewhere.length + openTasks.length === 0;
      // From the answer, not the setting: an answer to an earlier setting may come last.
      const toggle = h("button", {
        className: "link",
        id: "closed",
        textContent: tasks.closed ? "Hide closed tasks" : "Show closed tasks",
      });
      toggle.addEventListener("click", () => {
        showClosed = !tasks.closed;
        void this.refresh();
      });
      show(
        app,
        toolbar(),
        bar(),
        h(
          "div",
          { className: "scroll" },
          section(
            "Questions for you",
            ...inbox.questions.map((question) => questionRow(question, open)),
          ),
          section("New comments", ...elsewhere.map((task) => taskRow(task, open))),
          section("Open tasks", ...openTasks.map((task) => taskRow(task, open))),
          nothing &&
            h(
              "div",
              { className: "empty stack" },
              h("p", { className: "lead" }, "Nothing waits for you."),
              h(
                "p",
                { className: "muted" },
                "A task opens here from the toolbar panel, or with Alt+click on its pin " +
                  "or note on the page.",
              ),
            ),
          tasks.closed &&
            (section("Closed lately", ...tasks.closed.map((task) => taskRow(task, open))) ??
              h("p", { className: "section muted" }, "No task is closed yet.")),
          h("div", { className: "section" }, toggle),
        ),
      );
    });
  }

  /** Draws only what changed, and only while this is still the view. */
  private draw(stamp: string, draw: () => void): void {
    if (view !== this || stamp === this.shown) return;
    this.shown = stamp;
    draw();
  }
}

function unpaired(): HTMLElement {
  const pair = h("button", { className: "primary wide", textContent: "Pair with Tasket" });
  pair.addEventListener("click", () => void browser.runtime.openOptionsPage());
  return h(
    "section",
    { className: "section stack" },
    h("p", {}, "This browser is not paired with Tasket yet."),
    pair,
  );
}

class TaskView implements View {
  /** The task and its chat, drawn again whenever they change. */
  private readonly talk = h("div", {});
  private readonly hint = h("span", { className: "muted small grow" });
  /** Under the chat and outside what is drawn again, so that it keeps what is picked. */
  private readonly form = new PointsForm(() => this.ready());
  private readonly about = h("div", { className: "scroll" }, this.talk, this.form.element);
  private readonly problem = h("p", { className: "error small", hidden: true });
  /** The problem shown is a failed refresh, which the next one that works takes down. */
  private stale = false;
  private readonly replying = h("p", { className: "line muted small", hidden: true });
  private readonly words = h("textarea", { rows: 2 });
  private readonly send = h("button", { className: "primary" });
  private readonly tray = new Tray((why) => {
    this.stale = false;
    this.problem.hidden = why === null;
    this.problem.textContent = why ?? "";
  });
  private replyTo: number | null = null;
  /** The comments not seen yet when they came into view: marked while the task stays open. */
  private readonly fresh = new Set<number>();
  private images = new Map<number, string>();
  private shown = "";
  private busy = false;
  /** An answer is on its way: the box and the form stay as they were sent. */
  private held = false;

  constructor(readonly id: number) {
    const back = h("button", { className: "ghost line", title: "All tasks, questions and news" });
    back.append(icon("back"), "All");
    back.addEventListener("click", () => open(null));
    this.words.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && (event.ctrlKey || event.metaKey)) void this.comment();
    });
    this.send.addEventListener("click", () => void this.comment());
    this.words.addEventListener("paste", (event) => void this.tray.paste(event));
    show(
      app,
      toolbar(),
      bar(back),
      this.about,
      h(
        "footer",
        { className: "section stack tight" },
        this.problem,
        h(
          "div",
          { className: "box stack tight" },
          this.replying,
          this.words,
          this.tray.list,
          h(
            "div",
            { className: "line" },
            this.tray.clip,
            this.hint,
            this.send,
          ),
        ),
      ),
    );
    show(this.talk, h("p", { className: "section muted" }, "Loading..."));
    this.ready();
  }

  /**
   * Whether the box can send, and what its hint says: points left open hold the answer
   * back, unless it is in words alone.
   */
  private ready(): void {
    const left = this.form.untouched ? 0 : this.form.left;
    this.send.disabled = this.held || left > 0;
    if (left > 0) {
      show(this.hint, left === 1 ? "1 point left" : `${left} points left`);
    } else if (this.form.picking && this.form.untouched) {
      show(this.hint, "Pick in each point, or answer in words");
    } else {
      show(this.hint, h("kbd", {}, "Ctrl+Enter"), " sends");
    }
  }

  /** A drag over the panel, or its drop: files go to the box. */
  dragged(event: DragEvent): void {
    if (event.type === "drop") this.tray.drop(event);
    else this.tray.over(event);
  }

  async refresh(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      this.draw(await ask({ type: "task", id: this.id }));
      if (this.stale) this.problem.hidden = true;
      this.stale = false;
    } catch (error) {
      if (view !== this) return;
      if (error instanceof Missing) {
        // The task was deleted: the list is what is left to show.
        open(null);
        return;
      }
      if (this.shown === "") {
        show(this.talk, failed(error));
      } else {
        // What is drawn may be out of date: say so until the task is read again.
        this.stale = true;
        this.problem.hidden = false;
        this.problem.textContent = errorText(error);
      }
    } finally {
      this.busy = false;
    }
  }

  /**
   * In view, a comment is seen as it comes. A window behind another still counts as
   * visible, so the user has to be at this one.
   */
  private async see(): Promise<void> {
    const here = await browser.windows.getCurrent().catch(() => null);
    if (here?.focused) await ask({ type: "seen", task: this.id }).catch(() => undefined);
  }

  private draw(detail: TaskDetail): void {
    if (view !== this) return;
    const { task, comments } = detail;
    // The newest of the agents' comments are the ones not seen yet. A summary is none of
    // them: the server does not count it.
    const theirs = comments.filter((comment) => comment.author.kind !== "user" && !comment.done);
    const unseen = task.new_comments > 0 ? theirs.slice(-task.new_comments) : [];
    for (const comment of unseen) this.fresh.add(comment.id);
    if (unseen.length > 0 && document.visibilityState === "visible") void this.see();
    const asked = task.status === "blocked";
    const whom = task.assignee_name ?? "the agent";
    // The user's comment on a done task gives it back to its agent (plan section 7).
    const reopens = task.status === "done" && task.kind === "task";
    // The question the task waits on: its own, or the last one asked on it.
    const question = asked ? comments.findLast((comment) => comment.kind === "question") : null;
    const own = asked && task.kind === "question";
    const points = (own ? task.points : question?.points) ?? [];
    const picking = points.length > 0;
    this.form.fit(picking ? (own ? "own" : question!.id) : null, points);
    this.ready();
    this.words.placeholder = picking
      ? "A comment on the whole, if you have one"
      : asked
        ? "Your answer"
        : `A comment for ${whom}${reopens ? " reopens the task" : ""}`;
    this.send.textContent = asked ? "Answer" : "Comment";

    const stamp = JSON.stringify(detail) + Math.floor(Date.now() / 60_000);
    if (stamp === this.shown) return;
    const first = this.shown === "";
    this.shown = stamp;
    const kept = this.about.scrollTop;
    const atEnd = this.about.scrollHeight - kept - this.about.clientHeight < 40;
    // The form shows the open question's points: the question does not list them too.
    const inForm = picking && !own ? question!.id : null;
    show(this.talk, this.story(task), this.chat(detail, inForm, picking && own));
    // A new comment comes into view unless the user reads further up.
    this.about.scrollTop = first || atEnd ? this.about.scrollHeight : kept;
  }

  /** The task: what it is and where it stands. */
  private story(task: TaskDetail["task"]): HTMLElement {
    const own = task.kind === "question";
    const who = task.assignee_name;
    const standing = h("div", { className: "line" }, statusChip(task, own));
    if (who) standing.append(tile(who, task.assignee), h("span", {}, who));
    standing.append(
      h("span", { className: "muted small" }, `${own ? "asked" : "filed"} ${ago(task.created_at)}`),
    );
    return h(
      "section",
      { className: "section stack" },
      h(
        "p",
        { className: "title" },
        h("span", { className: "id" }, `#${task.id} `),
        own ? `${who ?? "An agent"} asks` : task.title,
      ),
      standing,
    );
  }

  /**
   * What the user wrote and picked: the task as its filer's first message. A question of
   * its own lists its points there, unless they are `inForm`.
   */
  private opening(detail: TaskDetail, inForm: boolean): HTMLElement | null {
    const { task } = detail;
    // A server from before files sends none. An image too large for an agent to be shown
    // inline stands with the files, and is a picture here all the same.
    const files = detail.files ?? [];
    const pictures = [...detail.attachments, ...files.filter(isPicture)];
    const own = task.kind === "question";
    const said = h("div", { className: "said opening stack" });
    // A task's title is its body's first line unless the user gave one.
    if (own || task.body.trim() !== task.title) {
      said.append(h("p", { className: "words lead" }, task.body.trim()));
    }
    // A server from before points sends none.
    if (!inForm && task.points?.length) said.append(listed(task.points));
    if (task.done_when) said.append(fact("Done when", task.done_when));
    const anchor = task.anchor;
    // A task filed in a desktop app shows here without where it was picked.
    const capture = task.context && "page" in task.context ? task.context : null;
    if (capture || anchor) {
      const page = capture?.page.url ?? anchor!.page;
      const element = capture?.element?.selector ?? anchor?.element;
      const captured = h(
        "div",
        { className: "captured stack tight" },
        h("a", { href: page, target: "_blank", rel: "noreferrer" }, capture?.page.title || page),
      );
      if (element) captured.append(elementLine(element));
      said.append(captured);
    }
    for (const attachment of pictures) {
      said.append(this.picture(attachment, "The screenshot filed with the task"));
    }
    const others = attached(files.filter((file) => !isPicture(file)));
    if (others) said.append(others);
    return said.childElementCount > 0 ? said : null;
  }

  /** A picture in the chat, which a click opens large in a tab of its own. */
  private picture(attachment: Attachment, alt: string): HTMLElement {
    const shot = h("img", { className: "shot", alt });
    const larger = h("button", { className: "picture", title: "Open the picture in a new tab" });
    larger.append(shot);
    larger.addEventListener("click", () => void openAttachment(attachment, larger));
    const known = this.images.get(attachment.id);
    if (known) {
      shot.src = known;
    } else {
      void ask({ type: "image", id: attachment.id }).then(
        (data) => {
          this.images.set(attachment.id, data);
          shot.src = data;
        },
        () => larger.replaceWith(h("span", { className: "muted small" }, "No picture")),
      );
    }
    return larger;
  }

  /**
   * The discussion as a chat (plan, Phase 7b): an agent's messages on the left beside its
   * tile, the user's on the right, a run from one speaker under one name. Each summary
   * the task was completed with is its author's message, and a line stands where a comment
   * reopened it.
   */
  private chat(detail: TaskDetail, inForm: number | null, ownInForm: boolean): HTMLElement {
    const { task, comments } = detail;
    const list = h("section", { className: "section chat" });
    let last: string | null = null;
    const say = (author: Author, said: HTMLElement): void => {
      const who = author.kind === "agent" ? `${author.id}:${author.name}` : "";
      list.append(turn(author, who !== last, said));
      last = who;
    };
    const opening = this.opening(detail, ownInForm);
    if (opening) {
      if (task.kind === "question") opening.classList.add("asks");
      say(task.created_by, opening);
    }
    // A task completed before summaries were comments holds only its last one, and not who
    // wrote it or when: it stands in the chat as the task's result, under nobody's name.
    const label = reopened(task) ? "Earlier result" : "Result";
    const filed = comments.some((comment) => comment.done);
    let summary =
      task.result && !filed ? h("div", { className: "result" }, fact(label, task.result)) : null;
    const result = (): void => {
      if (!summary) return;
      list.append(summary);
      summary = null;
      last = null;
    };
    let reopens = reopened(task);
    const ids = new Set(comments.map((comment) => comment.id));
    for (const comment of comments) {
      if (task.finished_at !== null && comment.created_at > task.finished_at) {
        result();
        if (reopens && comment.author.kind === "user") {
          list.append(h("p", { className: "mark muted small" }, "Reopened by your comment"));
          last = null;
          reopens = false;
        }
      }
      say(comment.author, this.said(comment, ids, comment.id !== inForm));
    }
    result();
    if (list.childElementCount === 0) {
      list.append(h("p", { className: "muted" }, "Nothing said yet."));
    }
    return list;
  }

  /**
   * A comment's words over its id, what it is, its age and the way to reply to it. A
   * question's points are `listed` under its words.
   */
  private said(comment: Comment, ids: Set<number>, lists: boolean): HTMLElement {
    const reply = h("button", { className: "ghost small reply", textContent: "Reply" });
    reply.addEventListener("click", () => this.answer(comment.id));
    // A server from before replies sends none.
    const to = comment.reply_to == null ? "" : ` to c${comment.reply_to}`;
    const note = comment.done ? "done" : to.trim();
    const what = { question: `question${to}`, answer: `answer${to}`, note }[comment.kind];
    const body = comment.body.trim();
    // A server from before comments took files sends none.
    const files = comment.attachments ?? [];
    const said = h(
      "div",
      { className: comment.kind === "question" ? "said asks" : "said" },
      comment.done && h("div", { className: "muted small" }, "Done"),
      // A comment may be its attachments alone.
      body && h("div", { className: "words lead" }, ...mentions(body, ids)),
      lists && comment.points?.length > 0 && listed(comment.points),
      ...files.filter(isPicture).map((file) => this.picture(file, nameOf(file))),
      attached(files.filter((file) => !isPicture(file))),
      h(
        "div",
        { className: "line about" },
        h("span", { className: "mono muted" }, `c${comment.id}`),
        what && h("span", { className: "what small" }, what),
        h("span", { className: "muted small" }, ago(comment.created_at)),
        this.fresh.has(comment.id) && h("span", { className: "chip work" }, "new"),
        reply,
      ),
    );
    said.id = `c${comment.id}`;
    return said;
  }

  /** The box answers this comment, until the user takes that back. */
  private answer(comment: number | null): void {
    this.replyTo = comment;
    this.replying.hidden = comment === null;
    if (comment !== null) {
      const cancel = h("button", { className: "ghost", title: "Reply to none after all" });
      cancel.append(icon("close", 12));
      cancel.addEventListener("click", () => this.answer(null));
      show(this.replying, `Replying to c${comment}`, cancel);
      this.words.focus();
    }
  }

  private async comment(): Promise<void> {
    const body = this.words.value.trim();
    if (this.send.disabled) return;
    const picks = this.form.picking ? this.form.picks() : [];
    // Read with the picks: while the files upload, the form may be fitted to a newer
    // question.
    const picksOn = picks.length > 0 ? this.form.question : null;
    if (!body && this.tray.empty && picks.length === 0) return;
    this.sending(true);
    this.problem.hidden = true;
    this.stale = false;
    try {
      const attachments = await this.tray.upload();
      const replyTo = this.replyTo;
      const detail = await ask({
        type: "comment",
        task: this.id,
        body,
        replyTo,
        attachments,
        picks,
        picksOn,
      });
      this.words.value = "";
      this.tray.clear();
      this.answer(null);
      this.draw(detail);
      this.about.scrollTop = this.about.scrollHeight;
    } catch (error) {
      this.problem.hidden = false;
      this.problem.textContent = errorText(error);
    } finally {
      this.sending(false);
    }
  }

  /** The box stays as it was sent while its files upload, which may take a while. */
  private sending(on: boolean): void {
    this.held = on;
    this.words.readOnly = on;
    this.tray.busy = on;
    this.form.busy = on;
    this.ready();
  }
}

/**
 * The selector, which outlines its element on the page while pointed at; the eye also
 * brings it into view.
 */
function elementLine(element: string): HTMLElement {
  const note = h("span", { className: "muted small", hidden: true });
  const eye = h("button", { className: "ghost", title: "Show it on the page" });
  eye.append(icon("eye"));
  const line = h(
    "div",
    { className: "line pointed" },
    h("span", { className: "mono words grow" }, element),
    eye,
  );
  let again = 0;
  line.addEventListener("mouseenter", () => {
    void showElement(element, false, note);
    // A redraw that takes the line away, or the panel closing, sends no mouseleave.
    again = window.setInterval(() => {
      if (line.isConnected) void showElement(element, false, note);
      else clearInterval(again);
    }, POINTED_AGAIN);
  });
  line.addEventListener("mouseleave", () => {
    clearInterval(again);
    void hideElement();
  });
  eye.addEventListener("click", () => void showElement(element, true, note));
  return h("div", { className: "stack tight" }, line, note);
}

/** A question of its own is "answered" once done: there was nothing to do. */
function statusChip(task: TaskDetail["task"], own: boolean): HTMLElement {
  const label = own && task.status === "done" ? "answered" : statusWord(task);
  return h("span", { className: CHIP[task.status] }, label);
}

function fact(name: string, said: string): HTMLElement {
  return h(
    "div",
    { className: "stack tight" },
    h("h2", {}, name),
    h("p", { className: "words" }, said),
  );
}

/**
 * A PNG, JPEG or WebP, which the server tells from the bytes and serves as an image, of no
 * more pixels than a page should decode (tasket-types MAX_PICTURE_PIXELS).
 */
function isPicture(attachment: Attachment): boolean {
  const pixels = (attachment.width ?? 0) * (attachment.height ?? 0);
  return ["image/png", "image/jpeg", "image/webp"].includes(attachment.mime) && pixels <= 24e6;
}

/** What to call an attachment: its name, or its file's when it came without one. */
function nameOf(attachment: Attachment): string {
  const kinds: Record<string, string> = {
    "image/png": "png",
    "image/jpeg": "jpg",
    "image/webp": "webp",
  };
  return attachment.name ?? `${attachment.id}.${kinds[attachment.mime] ?? "bin"}`;
}

/** The files attached that are no pictures, a line each with its name and size. */
function attached(attachments: Attachment[]): HTMLElement | null {
  if (attachments.length === 0) return null;
  const lines = h("div", { className: "attached stack tight" });
  for (const attachment of attachments) {
    const name = nameOf(attachment);
    const line = h("button", {
      className: "link mono",
      title: `Download ${name}`,
      textContent: `${name} · ${sizeText(attachment.size)}`,
    });
    line.addEventListener("click", () => void openAttachment(attachment, line));
    lines.append(line);
  }
  return lines;
}

/**
 * The addresses of the pictures opened in tabs, by attachment. Each is asked for once, also
 * while it is on its way, and its tab shows it for as long as this panel, which made the
 * address, is open.
 */
const shown = new Map<number, Promise<string>>();

/** An address in this page for an attachment's bytes. */
async function addressOf(id: number): Promise<string> {
  // They come through the background, which holds the server's token.
  const data = await ask({ type: "image", id });
  return URL.createObjectURL(await (await fetch(data)).blob());
}

/** Puts why a click failed under what was clicked, or takes that away again. */
function notOpened(from: HTMLElement, why: string | null): void {
  const said = from.nextElementSibling;
  if (said?.classList.contains("why")) said.remove();
  from.classList.toggle("error", why !== null);
  if (why !== null) from.after(h("span", { className: "why error small" }, why));
}

/**
 * Shows a picture in a tab of its own and hands any other file to the browser as a
 * download under its name: a page cannot open a file on the disk. `from` is what was
 * clicked.
 */
async function openAttachment(attachment: Attachment, from: HTMLElement): Promise<void> {
  const picture = isPicture(attachment);
  let address = shown.get(attachment.id);
  if (!address) {
    address = addressOf(attachment.id);
    if (picture) shown.set(attachment.id, address);
  }
  try {
    const url = await address;
    if (picture) {
      // Not `window.open`, which Chrome refuses once the click is a few seconds old.
      await browser.tabs.create({ url });
    } else {
      h("a", { href: url, download: nameOf(attachment) }).click();
      // After the browser has taken the download.
      setTimeout(() => URL.revokeObjectURL(url), 60_000);
    }
    notOpened(from, null);
  } catch (error) {
    shown.delete(attachment.id);
    notOpened(from, errorText(error));
  }
}

/** One message on its speaker's side. The first of a run carries the name, an agent's its tile. */
function turn(author: Author, first: boolean, said: HTMLElement): HTMLElement {
  const mine = author.kind === "user";
  const column = h("div", { className: "run" });
  if (first) column.append(h("span", { className: "who" }, mine ? "You" : author.name));
  column.append(said);
  const row = h("div", { className: `turn${mine ? " mine" : ""}${first ? " first" : ""}` });
  if (author.kind === "agent") {
    row.append(first ? tile(author.name, author.id) : h("span", { className: "tile none" }));
    const color = hue(author.id);
    if (color) {
      row.classList.add("hued");
      row.style.setProperty("--hue", color);
    }
  } else {
    said.classList.add("mine");
  }
  row.append(column);
  return row;
}

/** The text with each `c31` that names a comment of this task as a link to it. */
function mentions(text: string, ids: Set<number>): (Node | string)[] {
  const parts: (Node | string)[] = [];
  let from = 0;
  for (const match of text.matchAll(/\bc(\d+)\b/g)) {
    const id = Number(match[1]);
    if (!ids.has(id)) continue;
    parts.push(text.slice(from, match.index));
    const link = h("a", { href: `#c${id}` }, match[0]);
    link.addEventListener("click", (event) => {
      event.preventDefault();
      const target = document.getElementById(`c${id}`);
      if (!target) return;
      target.scrollIntoView({ block: "nearest", behavior: "smooth" });
      target.classList.add("flash");
      setTimeout(() => target.classList.remove("flash"), 1200);
    });
    parts.push(link);
    from = match.index + match[0].length;
  }
  parts.push(text.slice(from));
  return parts;
}

// Last: the views are classes, which exist only from their declaration on.
void start();
