// Statement (SPEC-0020 §4.12): white lead phrase + muted continuation.
import { type UiComponent, h } from "./types";

export interface StatementProps {
  lead: string;
  rest?: string;
  size?: "sm" | "md" | "lg";
}

export function Statement(props: StatementProps): UiComponent<StatementProps> {
  let p = { ...props };
  const el = h("p");
  const render = (): void => {
    el.className = `ui-statement ui-statement--${p.size ?? "md"}`;
    const lead = h("b", "ui-statement__lead", p.lead);
    el.replaceChildren(lead);
    if (p.rest !== undefined && p.rest !== "") el.append(` ${p.rest}`);
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      el.remove();
    },
  };
}
