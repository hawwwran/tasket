// The few icons the pages draw, as the app's icon font has them: strokes on a 16 px grid.

const PATHS = {
  back: "M9.5 3.5 5 8l4.5 4.5M5 8h8",
  // A paperclip.
  clip: "M13 7.6 8.1 12.5a3.1 3.1 0 0 1-4.4-4.4l5.2-5.2a2.1 2.1 0 0 1 3 3L6.8 11a1 1 0 0 1-1.5-1.5L9.9 5",
  close: "M4 4l8 8M12 4l-8 8",
  // Sliders: at 16 px a gear's teeth read as a sun.
  options: "M2.5 5h5M11 5h2.5M2.5 11h2.5M8.5 11h5M9.25 3.25v3.5M6.75 9.25v3.5",
  out: "M6.5 3.5h-3v9h9v-3M9 3.5h3.5V7M12.5 3.5 7.5 8.5",
  // A window with a pane down its right side.
  panel: "M2.5 3.5h11v9h-11zM9.5 3.5v9",
  pick: "M4 2v10.5l2.6-2.3 1.8 3.8 1.6-.7-1.8-3.8 3.4-.1z",
  eye:
    "M1.5 8s2.5-4.5 6.5-4.5 6.5 4.5 6.5 4.5-2.5 4.5-6.5 4.5S1.5 8 1.5 8z" +
    "M8 6.2a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 1 1 0-3.6z",
} as const;

export type IconName = keyof typeof PATHS;

export function icon(name: IconName, size = 16): SVGSVGElement {
  const NS = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.6");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", PATHS[name]);
  svg.append(path);
  return svg;
}
