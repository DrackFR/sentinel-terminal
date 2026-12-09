// SQQ Builder (SPEC-0016 §4.10): a guided composer in pipeline-ordered stage cards whose emitted
// SQQ text updates live in a read-only code view. Validate (`query.compile`), Run preview
// (`query.run` → Arrow → kit DataTable, ≤ 100 rows), Save as… (`studio.query.save`) and Insert
// (M1: clipboard write from the click gesture). A query without a valid `as_of` cannot be inserted
// or saved (Rule D3). Function and field names come only from the catalog responses.
import { Button, type Column, DataTable, EmptyState, Statement, TextInput, fmtNumber } from "../../../ui";
import { type DecodedTable, decodeArrow } from "../shared/arrow";
import { Disposer, el } from "../shared/dom";
import type { CompileResult, QueryError } from "../shared/dto";
import type { SqqBuilderMount, SqqEnv } from "./api";
import { CARD_ORDER, type CardCtx, type CardId, renderCard } from "./cards";
import { loadSqqCatalog, type SqqCatalog } from "./catalog";
import { type BuilderState, byteToIndex, emitSqq, emptyState, hasValidAsOf, parseSqq } from "./model";
import { createSqqCodeView } from "./view";
import { wrapInput } from "./wrap";
import "./sqq.css";

const PREVIEW_LIMIT = 100;

type Status = { kind: "idle" | "busy" | "ok" | "error" | "info"; text: string };

export function mountSqqBuilder(container: HTMLElement, env: SqqEnv): SqqBuilderMount {
  const d = new Disposer();
  const root = el("div", "sqqb");
  root.dataset["sqPanel"] = "sqq-builder";
  const cardsEl = el("div", "sqqb__cards");
  const dock = el("div", "sqqb__dock");
  root.append(cardsEl, dock);
  container.append(root);

  let cat: SqqCatalog | undefined;
  let state: BuilderState = emptyState(env.defaultAsOf());
  let pending: string | undefined;
  let current = "";
  let validatedText: string | undefined;
  const cardHosts = new Map<CardId, { host: HTMLElement; d: Disposer }>();

  // ---- Dock: code view, E301 notice, actions, diagnostics, preview ----
  const view = createSqqCodeView("Emitted SQQ");
  d.add(() => view.destroy());
  const dockHead = el("div", "sqqb__dock-head");
  const statusEl = el("span", "sqqb__status");
  statusEl.setAttribute("role", "status");
  statusEl.setAttribute("aria-live", "polite");
  const dockTitle = el("span", "sqqb__dock-title");
  dockTitle.append(el("span", "sq-label", "SQQ"), el("span", "sqqb__dock-desc", "emitted query · read-only"));
  dockHead.append(dockTitle, el("span", "sqqb-spacer"), statusEl);
  const e301 = el("div", "sqqb__e301");
  e301.append(d.own(Statement({ lead: "E301 · no as_of.", rest: "Insert and Save need an explicit knowledge instant.", size: "sm" })).el);
  // An unfilled universe (e.g. members("")) is never a valid query: Validate, Insert and Save wait for it.
  const noUniverse = el("div", "sqqb__notice sqqb__nouniv");
  noUniverse.dataset["sqqNoUniverse"] = "";
  noUniverse.append(d.own(Statement({ lead: "No universe yet.", rest: "Fill the Universe card (an index, ids or a screen); Insert and Save stay off until then.", size: "sm" })).el);
  noUniverse.hidden = true;
  const actions = el("div", "sqqb__actions");
  const btnValidate = d.own(Button({ label: "Validate", icon: "check", variant: "glass", size: "sm", onClick: () => void validate() }));
  const btnRun = d.own(Button({ label: "Run preview", icon: "table", variant: "glass", size: "sm", onClick: () => void runPreview() }));
  const btnSave = d.own(Button({ label: "Save as…", icon: "save", variant: "ghost", size: "sm", onClick: () => openSave() }));
  const btnInsert = d.own(Button({ label: "Insert", icon: "export", variant: "accent", size: "sm", onClick: () => insert() }));
  btnValidate.el.dataset["act"] = "validate";
  btnRun.el.dataset["act"] = "run";
  btnSave.el.dataset["act"] = "save";
  btnInsert.el.dataset["act"] = "insert";
  actions.append(btnValidate.el, btnRun.el, el("span", "sqqb-spacer"), btnSave.el, btnInsert.el);
  const saveForm = el("div", "sqqb__save");
  saveForm.hidden = true;
  const errorsEl = el("div", "sqqb__errors");
  errorsEl.setAttribute("role", "list");
  errorsEl.setAttribute("aria-label", "Diagnostics");
  const previewEl = el("div", "sqqb__preview");
  dock.append(dockHead, view.el, noUniverse, e301, actions, saveForm, errorsEl, previewEl);
  let previewD = new Disposer();
  let errorsD = new Disposer();
  d.add(() => previewD.dispose());
  d.add(() => errorsD.dispose());

  const setStatus = (s: Status): void => {
    statusEl.textContent = s.text;
    statusEl.title = s.text;
    statusEl.dataset["kind"] = s.kind;
  };

  // ---- Emit ----
  /** True while no universe term is usable: no terms, an empty raw expression or a required argument left blank. */
  const universeMissing = (): boolean => {
    if (cat === undefined) return true;
    if (state.universeRaw !== null) return state.universeRaw.trim() === "";
    if (state.universe.length === 0) return true;
    const sigs = cat.universeSigs;
    return state.universe.some((t) => (sigs.get(t.ctor) ?? []).some((p) => p.required && (t.args[p.name] ?? "").trim().replace(/^""$/, "") === ""));
  };
  const canCommit = (): boolean => hasValidAsOf(state) && /\bas_of\b/.test(current) && !universeMissing();
  let painted = "";
  const paintButtons = (): void => {
    const ok = canCommit();
    const ready = cat !== undefined;
    const project = env.projectId();
    const noUniv = ready && universeMissing();
    e301.hidden = !ready || state.asOf.instant.trim() !== "";
    noUniverse.hidden = !noUniv;
    // Kit buttons rebuild their content on update: repaint only when the state actually changes.
    const key = `${ok}|${ready}|${noUniv}|${project ?? ""}`;
    if (key === painted) return;
    painted = key;
    const why = noUniv ? "Choose a universe first" : "E301: a query without as_of cannot be";
    btnValidate.update({ disabled: !ready });
    btnRun.update({ disabled: !ready || noUniv, title: noUniv ? "Choose a universe first" : "Run the query on up to 100 rows" });
    btnInsert.update({ disabled: !ok, title: ok ? "Copy the query to the clipboard" : noUniv ? why : `${why} inserted` });
    btnSave.update({
      disabled: !ok || project === undefined,
      title: project === undefined ? "Open a project to save queries" : ok ? "Save into the project's queries folder" : noUniv ? why : `${why} saved`,
    });
  };
  const emit = (): void => {
    if (cat === undefined) return;
    current = emitSqq(state, cat.universeSigs);
    view.setText(current);
    if (validatedText !== undefined && validatedText !== current) {
      // Diagnostics and spans belong to the validated text: drop them once it changes.
      validatedText = undefined;
      clearDiagnostics();
      setStatus({ kind: "idle", text: "Edited · not validated" });
    }
    paintButtons();
  };

  // ---- Cards ----
  const ctx = (): CardCtx => ({
    env,
    cat: cat as SqqCatalog,
    state: () => state,
    changed: emit,
    rebuild(id) {
      buildCard(id);
      emit();
    },
  });
  const buildCard = (id: CardId): void => {
    const slot = cardHosts.get(id);
    if (slot === undefined || cat === undefined) return;
    const focusedLabel = slot.host.contains(document.activeElement) ? (document.activeElement as HTMLElement).getAttribute("aria-label") : null;
    slot.d.dispose();
    slot.d = new Disposer();
    renderCard(slot.host, id, ctx(), slot.d);
    if (focusedLabel !== null) [...slot.host.querySelectorAll<HTMLElement>("[aria-label]")].find((n) => n.getAttribute("aria-label") === focusedLabel)?.focus();
  };
  const buildAll = (): void => {
    for (const id of CARD_ORDER) {
      let slot = cardHosts.get(id);
      if (slot === undefined) {
        const host = el("section", "sqqb-card");
        host.dataset["card"] = id;
        cardsEl.append(host);
        slot = { host, d: new Disposer() };
        cardHosts.set(id, slot);
      }
      buildCard(id);
    }
  };
  d.add(() => {
    for (const s of cardHosts.values()) s.d.dispose();
  });

  const applyText = (text: string): void => {
    if (cat === undefined) {
      pending = text;
      return;
    }
    state = parseSqq(text, cat.universeSigs);
    clearDiagnostics();
    clearPreview();
    buildAll();
    emit();
    setStatus({ kind: "idle", text: "Loaded · not validated" });
  };

  // ---- Diagnostics ----
  const clearDiagnostics = (): void => {
    errorsD.dispose();
    errorsD = new Disposer();
    errorsEl.replaceChildren();
    view.mark([]);
  };
  const showErrors = (text: string, errors: readonly QueryError[]): void => {
    clearDiagnostics();
    const spans = errors.map((e) => [byteToIndex(text, e.span[0]), byteToIndex(text, e.span[1])] as const);
    // Whole-text spans (e.g. a missing stage) would paint everything: list them, do not mark them.
    view.mark(spans.filter(([a, b]) => !(a === 0 && b >= text.length)));
    errors.forEach((e, i) => {
      const item = el("button", "sqqb-error");
      item.type = "button";
      item.setAttribute("role", "listitem");
      item.dataset["code"] = e.code;
      const code = el("span", "sqqb-error__code", e.code);
      const msg = el("span", "sqqb-error__msg", e.message);
      item.append(code, msg);
      if (e.hint !== undefined) item.append(el("span", "sqqb-error__hint", e.hint));
      errorsD.on(item, "click", () => {
        const span = spans[i];
        if (span !== undefined) view.mark([span], span[0]);
      });
      errorsEl.append(item);
    });
  };

  const validate = async (): Promise<void> => {
    if (cat === undefined) return;
    const text = current;
    if (universeMissing()) {
      validatedText = text;
      clearDiagnostics();
      setStatus({ kind: "error", text: "Not valid · no universe" });
      noUniverse.hidden = false;
      return;
    }
    setStatus({ kind: "busy", text: "Validating…" });
    try {
      const res = await env.client.control<CompileResult>("query.compile", { text });
      if (d.disposed || text !== current) return;
      validatedText = text;
      if (res.ok) {
        clearDiagnostics();
        setStatus({ kind: "ok", text: `Valid · ${res.query_hash.slice(0, 12)}` });
      } else {
        showErrors(text, res.errors);
        setStatus({ kind: "error", text: `${res.errors.length} ${res.errors.length === 1 ? "error" : "errors"}` });
      }
    } catch (err) {
      if (!d.disposed) setStatus({ kind: "error", text: `Validation failed: ${err instanceof Error ? err.message : String(err)}` });
    }
  };

  // ---- Preview ----
  const clearPreview = (): void => {
    previewD.dispose();
    previewD = new Disposer();
    previewEl.replaceChildren();
  };
  const cellText = (t: DecodedTable, ci: number, r: number): string | number | null => {
    const c = t.columns[ci];
    const v = c?.values[r] ?? null;
    if (v === null || c === undefined) return null;
    if (c.temporal && typeof v === "number") return new Date(v).toISOString().slice(0, 10);
    if (typeof v === "number") return Number.isInteger(v) ? fmtNumber(v, { dp: 0 }) : fmtNumber(v, { dp: Math.abs(v) < 10 ? 3 : 2 });
    return String(v);
  };
  const runPreview = async (): Promise<void> => {
    if (cat === undefined) return;
    const text = current;
    setStatus({ kind: "busy", text: "Running preview…" });
    clearPreview();
    try {
      const buf = await env.client.arrow("query.run", { text, limit: PREVIEW_LIMIT });
      if (d.disposed) return;
      const t = decodeArrow(buf);
      const n = Math.min(t.rows, PREVIEW_LIMIT);
      const rows = Array.from({ length: n }, (_, i) => i);
      const columns: Column<number>[] = t.columns.map((c, ci) => ({
        id: c.name,
        header: c.name,
        align: c.numeric ? "right" : "left",
        width: c.temporal ? "92px" : c.numeric ? "80px" : "minmax(132px, 1fr)",
        value: (r) => cellText(t, ci, r),
      }));
      const head = el("div", "sqqb__preview-head");
      head.append(el("span", "sq-label", "Preview"), el("span", "sqqb__preview-count", `${n} ${n === 1 ? "row" : "rows"}${env.demo ? " · Demo data" : ""}`));
      const table = previewD.own(DataTable<number>({ columns, rows, rowKey: (r) => String(r), maxRows: PREVIEW_LIMIT }));
      const scroller = el("div", "sqqb__preview-scroll");
      scroller.append(table.el);
      previewEl.replaceChildren(head, scroller);
      setStatus({ kind: "ok", text: `Preview · ${n} ${n === 1 ? "row" : "rows"}` });
    } catch (err) {
      if (d.disposed) return;
      const msg = err instanceof Error ? err.message : String(err);
      const code = (err as { code?: unknown }).code;
      previewEl.replaceChildren(previewD.own(EmptyState({ lead: "Preview failed.", rest: `${typeof code === "string" ? `${code}: ` : ""}${msg}` })).el);
      setStatus({ kind: "error", text: "Preview failed" });
    }
  };

  // ---- Save / Insert ----
  let saveD = new Disposer();
  d.add(() => saveD.dispose());
  const closeSave = (): void => {
    saveD.dispose();
    saveD = new Disposer();
    saveForm.replaceChildren();
    saveForm.hidden = true;
  };
  const openSave = (): void => {
    const project = env.projectId();
    if (project === undefined || !canCommit()) return;
    closeSave();
    const alias = state.selects.find((s) => s.alias.trim() !== "")?.alias.trim() ?? "query";
    const path = wrapInput(saveD.own(TextInput({ value: `queries/${alias}.sqq`, size: "md", label: "Save path", placeholder: "queries/name.sqq" })), true);
    path.el.classList.add("sqqb-grow");
    const doSave = async (): Promise<void> => {
      const p = path.input.value.trim();
      if (!/^queries\/[\w\-./]+\.sqq$/.test(p) || p.includes("..")) {
        path.update({ invalid: true });
        return;
      }
      const text = current;
      setStatus({ kind: "busy", text: "Saving…" });
      try {
        const res = await env.client.control<{ saved: boolean; path?: string; errors?: readonly QueryError[] }>("studio.query.save", { project_id: project, path: p, text });
        if (d.disposed) return;
        if (res.saved) {
          closeSave();
          setStatus({ kind: "ok", text: `Saved · ${res.path ?? p}` });
        } else {
          showErrors(text, res.errors ?? []);
          setStatus({ kind: "error", text: "Not saved: the query has errors" });
        }
      } catch (err) {
        if (!d.disposed) setStatus({ kind: "error", text: `Save failed: ${err instanceof Error ? err.message : String(err)}` });
      }
    };
    const ok = saveD.own(Button({ label: "Save", variant: "accent", size: "sm", onClick: () => void doSave() }));
    const cancel = saveD.own(Button({ label: "Cancel", variant: "ghost", size: "sm", onClick: closeSave }));
    saveD.on<KeyboardEvent>(path.input, "keydown", (ev) => {
      if (ev.key === "Enter") void doSave();
      else if (ev.key === "Escape") closeSave();
    });
    saveForm.replaceChildren(path.el, ok.el, cancel.el);
    saveForm.hidden = false;
    path.input.focus();
    path.input.select();
  };
  const insert = (): void => {
    if (!canCommit()) return;
    const clip = (navigator as Navigator & { clipboard?: Clipboard }).clipboard;
    if (clip === undefined || typeof clip.writeText !== "function") {
      setStatus({ kind: "error", text: "Clipboard unavailable" });
      return;
    }
    // Write-only, from the click gesture.
    clip.writeText(current).then(
      () => {
        if (!d.disposed) setStatus({ kind: "ok", text: "Copied to the clipboard" });
      },
      () => {
        if (!d.disposed) setStatus({ kind: "error", text: "Clipboard write refused" });
      },
    );
  };

  // ---- Load ----
  let focusPending = false;
  const focusFirst = (): void => {
    // The first empty input (usually the universe argument), else the first control.
    const inputs = [...cardsEl.querySelectorAll<HTMLInputElement>("input")].filter((i) => i.closest("[hidden]") === null);
    const target = inputs.find((i) => i.value.trim() === "") ?? inputs[0] ?? cardsEl.querySelector<HTMLElement>("button:not([disabled]), [tabindex='0']");
    target?.focus();
  };
  const loading = d.own(EmptyState({ lead: "Loading the function registry.", rest: "Stage cards appear when the catalog arrives." }));
  cardsEl.append(loading.el);
  setStatus({ kind: "busy", text: "Loading…" });
  paintButtons();
  loadSqqCatalog(env.client).then(
    (c) => {
      if (d.disposed) return;
      cat = c;
      loading.destroy();
      if (pending !== undefined) {
        const t = pending;
        pending = undefined;
        applyText(t);
      } else {
        const first = [...c.universeSigs.keys()].includes("members") ? "members" : ([...c.universeSigs.keys()][0] ?? "ids");
        state.universe = [{ op: "+", ctor: first, args: {} }];
        state.selects = [{ alias: "", expr: "" }];
        buildAll();
        emit();
        setStatus({ kind: "idle", text: "Not validated" });
      }
      if (focusPending) {
        focusPending = false;
        focusFirst();
      }
    },
    (err: unknown) => {
      if (d.disposed) return;
      loading.update({ lead: "The function registry is unavailable.", rest: err instanceof Error ? err.message : String(err) });
      setStatus({ kind: "error", text: "Registry unavailable" });
    },
  );

  return {
    load(text) {
      applyText(text);
    },
    text: () => (cat === undefined ? (pending ?? "") : current),
    focus() {
      // Before the catalog arrives there is nothing to focus: focus once the stage cards exist.
      if (cat === undefined) focusPending = true;
      else focusFirst();
    },
    setVisible(v) {
      root.hidden = !v;
      if (v) paintButtons();
    },
    unmount() {
      d.dispose();
      root.remove();
    },
  };
}
