// Sentinel-native approval cards (SPEC-0016 §4.8.1): Read / Edit / Run gates rendered by the Studio
// host — never by an extension. A card resolves `true` only on an explicit Approve click/key.
import { Button } from "../../../ui";
import { Disposer, el } from "./dom";

export type ApprovalKind = "read" | "edit" | "run";

export interface ApprovalRequest {
  readonly kind: ApprovalKind;
  /** Who asks (extension title). */
  readonly requester: string;
  readonly title: string;
  /** Key/value facts (path, cell count, bytes, where, network policy…). */
  readonly facts: readonly (readonly [string, string])[];
  /** Optional body (e.g. a cell-level diff). */
  readonly body?: HTMLElement;
  readonly approveLabel?: string;
}

export interface ApprovalQueue {
  readonly el: HTMLElement;
  request(r: ApprovalRequest): Promise<boolean>;
  /** Pending cards (tests). */
  pending(): number;
  /** Rejects every pending card (project switch, unmount). */
  rejectAll(): void;
  destroy(): void;
}

const KIND_LABEL: Readonly<Record<ApprovalKind, string>> = { read: "Read", edit: "Edit", run: "Run" };

export function createApprovalQueue(): ApprovalQueue {
  const root = el("div", "sq-approvals");
  root.setAttribute("aria-live", "polite");
  const open = new Map<HTMLElement, { resolve(v: boolean): void; d: Disposer }>();
  const settle = (card: HTMLElement, v: boolean): void => {
    const hit = open.get(card);
    if (hit === undefined) return;
    open.delete(card);
    hit.d.dispose();
    card.remove();
    root.hidden = open.size === 0;
    hit.resolve(v);
  };
  root.hidden = true;
  return {
    el: root,
    request(r) {
      return new Promise<boolean>((resolve) => {
        const d = new Disposer();
        const card = el("section", `sq-approval sq-approval--${r.kind}`);
        card.setAttribute("role", "dialog");
        card.setAttribute("aria-label", `${KIND_LABEL[r.kind]} approval: ${r.title}`);
        card.dataset["approval"] = r.kind;
        const head = el("header", "sq-approval__head");
        head.append(el("span", "sq-approval__kind", KIND_LABEL[r.kind]), el("span", "sq-approval__title", r.title), el("span", "sq-approval__who", r.requester));
        const facts = el("dl", "sq-approval__facts");
        for (const [k, v] of r.facts) facts.append(el("dt", "", k), el("dd", "", v));
        card.append(head, facts);
        if (r.body !== undefined) card.append(r.body);
        const actions = el("div", "sq-approval__actions");
        const approve = d.own(Button({ label: r.approveLabel ?? "Approve", variant: "accent", size: "sm", onClick: () => settle(card, true) }));
        approve.el.dataset["sqAction"] = "approve";
        const reject = d.own(Button({ label: "Reject", variant: "ghost", size: "sm", onClick: () => settle(card, false) }));
        reject.el.dataset["sqAction"] = "reject";
        actions.append(approve.el, reject.el);
        card.append(actions);
        d.on<KeyboardEvent>(card, "keydown", (ev) => {
          if (ev.key === "Escape") {
            ev.stopPropagation();
            settle(card, false);
          }
        });
        open.set(card, { resolve, d });
        root.append(card);
        root.hidden = false;
        queueMicrotask(() => approve.el.focus());
      });
    },
    pending: () => open.size,
    rejectAll() {
      for (const card of [...open.keys()]) settle(card, false);
    },
    destroy() {
      for (const card of [...open.keys()]) settle(card, false);
      root.remove();
    },
  };
}
