// What a box takes beside its words (plan, Phase 7b): files and images, pasted, dropped or
// chosen with the paperclip. They wait under the box, each with a button that takes it off
// again, and are uploaded when the box is sent: an upload nothing takes within a day is
// dropped by the server's housekeeping, and a box may stay open for longer. Serves the side
// panel's box and the picker's, which draws it inside its shadow root with its own styles.

import { h } from "./dom";
import { icon } from "./icons";
import { ask } from "./messages";

/** tasket-types MAX_FILE: the server takes no larger file. */
const MAX_FILE = 10 * 1024 * 1024;
/** What Chrome draws in an `img`, of what the server keeps as an image. */
const DRAWN = ["image/png", "image/jpeg", "image/webp"];

interface Item {
  file: File;
  /** The upload's id, once it is on the server: a send that failed later keeps it. */
  id: number | null;
  row: HTMLElement;
  /** The thumbnail's address, to let go of with the item. */
  thumb: string | null;
}

export class Tray {
  /** The paperclip, which opens the file chooser. */
  readonly clip = h("button", { type: "button", className: "ghost clip", title: "Attach files" });
  /** What is attached, a row each. Hidden while there is nothing. */
  readonly list = h("div", { className: "tray", hidden: true });
  private readonly chooser = h("input", { type: "file", multiple: true, hidden: true });
  private items: Item[] = [];
  private held = false;

  /** `complain` shows why a file was not taken, and takes that down again with null. */
  constructor(private readonly complain: (why: string | null) => void) {
    this.clip.append(icon("clip"), this.chooser);
    this.clip.addEventListener("click", (event) => {
      // The chooser's own click comes up through the button.
      if (event.target !== this.chooser) this.chooser.click();
    });
    this.chooser.addEventListener("change", () => {
      this.add([...(this.chooser.files ?? [])]);
      // The same file can be chosen again after it was taken off.
      this.chooser.value = "";
    });
  }

  get empty(): boolean {
    return this.items.length === 0;
  }

  /**
   * Holds the box's files as they are while the box is sent: what is uploaded is then what
   * is sent, and what was sent is what `clear` takes away. A paste or a drop is still
   * taken while held, so that Chrome does not open a dropped file, and adds nothing.
   */
  set busy(held: boolean) {
    this.held = held;
    this.clip.disabled = held;
  }

  /**
   * Ctrl+V. Takes the clipboard's files, unless it holds text as well, as after copying
   * cells of a spreadsheet: the box then gets the text. Answers whether it took the paste.
   */
  paste(event: ClipboardEvent): boolean {
    const clipboard = event.clipboardData;
    if (!clipboard || clipboard.files.length === 0 || clipboard.getData("text/plain") !== "") {
      return false;
    }
    event.preventDefault();
    this.add([...clipboard.files]);
    return true;
  }

  /** A drag over the box: lets files be dropped there. Answers whether it carries any. */
  over(event: DragEvent): boolean {
    if (!event.dataTransfer?.types.includes("Files")) return false;
    event.preventDefault();
    event.dataTransfer.dropEffect = this.held ? "none" : "copy";
    return true;
  }

  /** A drop on the box. Answers whether it took it. */
  drop(event: DragEvent): boolean {
    if (!this.over(event)) return false;
    this.add([...event.dataTransfer!.files]);
    return true;
  }

  /** Uploads what is not on the server yet, in order, and answers every file's id. */
  async upload(): Promise<number[]> {
    for (const item of this.items) {
      item.id ??= await ask({
        type: "upload",
        name: item.file.name,
        mime: item.file.type,
        data: await base64(item.file),
      });
    }
    return this.items.map((item) => item.id!);
  }

  clear(): void {
    this.busy = false;
    for (const item of [...this.items]) this.remove(item);
  }

  private add(files: File[]): void {
    if (this.held) return;
    const refused: string[] = [];
    for (const file of files) {
      if (file.size > MAX_FILE) {
        refused.push(file.name);
        continue;
      }
      const item: Item = { file, id: null, row: h("div", { className: "item" }), thumb: null };
      const name = h("span", { className: "name" }, `${file.name} · ${sizeText(file.size)}`);
      if (DRAWN.includes(file.type)) {
        item.thumb = URL.createObjectURL(file);
        const thumb = h("img", { className: "thumb", alt: "", src: item.thumb });
        // A page's own rules may keep the picker's box from drawing it: the name stays.
        thumb.addEventListener("error", () => thumb.remove());
        item.row.append(thumb);
      }
      const off = h("button", {
        type: "button",
        className: "ghost off",
        title: `Take ${file.name} off`,
      });
      off.append(icon("close", 12));
      off.addEventListener("click", () => this.remove(item));
      item.row.append(name, off);
      this.items.push(item);
      this.list.append(item.row);
    }
    this.list.hidden = this.empty;
    this.complain(
      refused.length > 0 ? `Over 10 MiB, which Tasket does not take: ${refused.join(", ")}` : null,
    );
  }

  private remove(item: Item): void {
    if (this.held) return;
    if (item.thumb) URL.revokeObjectURL(item.thumb);
    item.row.remove();
    this.items = this.items.filter((other) => other !== item);
    this.list.hidden = this.empty;
  }
}

/** A size as the app writes it: whole KiB up to a MiB, then MiB with one decimal. */
export function sizeText(bytes: number): string {
  const kib = Math.ceil(bytes / 1024);
  return kib < 1024 ? `${kib} KiB` : `${(bytes / (1 << 20)).toFixed(1)} MiB`;
}

/** Chrome's messages carry JSON only, so a file's bytes go to the background as base64. */
function base64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "");
    // A folder dropped from the file manager comes as a file that cannot be read.
    reader.onerror = () => reject(new Error(`${file.name} cannot be read.`));
    reader.readAsDataURL(file);
  });
}
