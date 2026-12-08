// EmptyState (SPEC-0020 §4.12): Statement plus optional actions.
import { Button } from "./Button";
import { Statement } from "./Statement";
import { type UiComponent, h } from "./types";

export interface EmptyStateProps {
  lead: string;
  rest?: string;
  actions?: { label: string; onClick: () => void }[];
}

export function EmptyState(props: EmptyStateProps): UiComponent<EmptyStateProps> {
  let p = { ...props };
  const el = h("div", "ui-empty");
  el.setAttribute("role", "status");
  let parts: { destroy(): void }[] = [];
  const render = (): void => {
    for (const c of parts) c.destroy();
    parts = [];
    const st = Statement({ lead: p.lead, ...(p.rest !== undefined ? { rest: p.rest } : {}), size: "sm" });
    parts.push(st);
    el.replaceChildren(st.el);
    if (p.actions !== undefined && p.actions.length > 0) {
      const row = h("div", "ui-empty__actions");
      p.actions.forEach((a, i) => {
        const b = Button({ label: a.label, variant: i === 0 ? "glass" : "ghost", size: "sm", onClick: () => a.onClick() });
        parts.push(b);
        row.append(b.el);
      });
      el.append(row);
    }
  };
  render();
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      render();
    },
    destroy() {
      for (const c of parts) c.destroy();
      el.remove();
    },
  };
}
