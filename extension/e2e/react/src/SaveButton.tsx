import type { ButtonHTMLAttributes } from "react";

export function SaveButton(props: ButtonHTMLAttributes<HTMLButtonElement>) {
  return <button type="button" className="save" {...props} />;
}
