// The screenshot of a task from the page: the visible tab, cropped to the picked elements
// plus a margin, or to the region the user dragged out, with the elements outlined. Runs
// in the service worker.

import type { Capture } from "@/api/Capture";
import type { Rect } from "@/api/Rect";

/** CSS pixels around the elements. */
const MARGIN = 32;
/**
 * What an agent gets with the task, inside a tool's answer (tasket-types MAX_SIDE and
 * MAX_IMAGE). The server takes a larger image too, but the agent then has to open its file.
 */
const MAX_SIDE = 2000;
const MAX_BYTES = 3 * 1024 * 1024;

export async function crop(shot: string, capture: Capture): Promise<Blob> {
  const viewport = capture.page.viewport;
  if (!viewport) {
    throw new Error("the page's size is unknown");
  }
  const { area, outlines } = framing(capture);
  const bitmap = await createImageBitmap(await (await fetch(shot)).blob());
  // Device pixels per CSS pixel, zoom included.
  const scale = bitmap.width / viewport.width;
  const clampX = (x: number) => Math.min(Math.max(x * scale, 0), bitmap.width);
  const clampY = (y: number) => Math.min(Math.max(y * scale, 0), bitmap.height);
  const left = clampX(area.x);
  const top = clampY(area.y);
  const width = clampX(area.x + area.width) - left;
  const height = clampY(area.y + area.height) - top;
  if (width < 1 || height < 1) {
    throw new Error("what was picked is out of view");
  }
  const fit = Math.min(1, MAX_SIDE / Math.max(width, height));
  const canvas = new OffscreenCanvas(
    Math.max(1, Math.round(width * fit)),
    Math.max(1, Math.round(height * fit)),
  );
  const context = canvas.getContext("2d")!;
  context.drawImage(bitmap, left, top, width, height, 0, 0, canvas.width, canvas.height);
  // Just outside each element, so its own border stays visible.
  const line = Math.max(2, Math.round(2 * scale * fit));
  context.strokeStyle = "#e5484d";
  context.lineWidth = line;
  for (const rect of outlines) {
    context.strokeRect(
      (rect.x * scale - left) * fit - line / 2,
      (rect.y * scale - top) * fit - line / 2,
      rect.width * scale * fit + line,
      rect.height * scale * fit + line,
    );
  }
  let shown = await canvas.convertToBlob({ type: "image/png" });
  // A page full of photos: quality gives way until it fits.
  for (const quality of [0.85, 0.7, 0.5]) {
    if (shown.size <= MAX_BYTES) break;
    shown = await canvas.convertToBlob({ type: "image/jpeg", quality });
  }
  return shown;
}

/** The part of the viewport to show, in CSS pixels, and the elements to outline in it. */
function framing(capture: Capture): { area: Rect; outlines: Rect[] } {
  // An element the page hid has an empty rect at 0,0, which is not where it was.
  const outlines = [capture.element, ...(capture.more ?? []).map((picked) => picked.element)]
    .map((element) => element?.rect)
    .filter((rect): rect is Rect => !!rect && (rect.width > 0 || rect.height > 0));
  if (capture.region) {
    return { area: capture.region, outlines };
  }
  if (outlines.length === 0) {
    throw new Error("the element has no position");
  }
  const left = Math.min(...outlines.map((rect) => rect.x)) - MARGIN;
  const top = Math.min(...outlines.map((rect) => rect.y)) - MARGIN;
  const right = Math.max(...outlines.map((rect) => rect.x + rect.width)) + MARGIN;
  const bottom = Math.max(...outlines.map((rect) => rect.y + rect.height)) + MARGIN;
  return { area: { x: left, y: top, width: right - left, height: bottom - top }, outlines };
}
