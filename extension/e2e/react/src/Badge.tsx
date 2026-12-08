import { createElement, type HTMLAttributes } from "react";

// Renders its element without JSX, as Emotion's styled components do.
export function Badge(props: HTMLAttributes<HTMLSpanElement>) {
  return createElement("span", { className: "badge", ...props });
}
