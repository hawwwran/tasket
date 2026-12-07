// The screenshot of a picked element: the visible tab, cropped to the element plus a
// margin, with the element outlined. Runs in the service worker.

import type { Rect } from "@/api/Rect";
import type { Size } from "@/api/Size";

/** CSS pixels around the element. */
const MARGIN = 32;
/** The server's limits (tasket-types MAX_SIDE and MAX_ATTACHMENT). */
const MAX_SIDE = 2000;
const MAX_BYTES = 3 * 1024 * 1024;

export async function crop(shot: string, rect: Rect, viewport: Size): Promise<Blob> {
  const bitmap = await createImageBitmap(await (await fetch(shot)).blob());
  // Device pixels per CSS pixel, zoom included.
  const scale = bitmap.width / viewport.width;
  const clampX = (x: number) => Math.min(Math.max(x * scale, 0), bitmap.width);
  const clampY = (y: number) => Math.min(Math.max(y * scale, 0), bitmap.height);
  const left = clampX(rect.x - MARGIN);
  const top = clampY(rect.y - MARGIN);
  const width = clampX(rect.x + rect.width + MARGIN) - left;
  const height = clampY(rect.y + rect.height + MARGIN) - top;
  if (width < 1 || height < 1) {
    throw new Error("the element is out of view");
  }
  const fit = Math.min(1, MAX_SIDE / Math.max(width, height));
  const canvas = new OffscreenCanvas(
    Math.max(1, Math.round(width * fit)),
    Math.max(1, Math.round(height * fit)),
  );
  const context = canvas.getContext("2d")!;
  context.drawImage(bitmap, left, top, width, height, 0, 0, canvas.width, canvas.height);
  // Just outside the element, so its own border stays visible.
  const line = Math.max(2, Math.round(2 * scale * fit));
  context.strokeStyle = "#e5484d";
  context.lineWidth = line;
  context.strokeRect(
    (rect.x * scale - left) * fit - line / 2,
    (rect.y * scale - top) * fit - line / 2,
    rect.width * scale * fit + line,
    rect.height * scale * fit + line,
  );
  const png = await canvas.convertToBlob({ type: "image/png" });
  return png.size <= MAX_BYTES ? png : canvas.convertToBlob({ type: "image/jpeg", quality: 0.85 });
}
