// @vitest-environment jsdom
// Review round 3 suspicion: "+1 DOM node per open/close for every pack code". Mounts every pack code
// through its registration (the lazy stub, then the real chunk), waits until the body has painted
// and its tooltips/popovers could exist, unmounts, and counts every element left in the document
// (body and head) and every listener-bearing node the pack attached outside its container.
import { afterEach, describe, expect, it } from "vitest";
import { WIDGET_REGISTRATIONS } from "../index";
import { fakeHost, flush, mountCtx, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

const CODES = ["QNT", "WIDGETS", ".FSCORE", ".OSCBT", ".BONDRV", ".EQRV", ".ECODASH", ".TECHA", ".EARNMON", ".VOLARB"];
const CYCLES = 3;

const count = (): number => document.querySelectorAll("*").length;

async function openClose(code: string): Promise<void> {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(code)) ?? WIDGET_REGISTRATIONS.find((r) => r.codes.includes(".*"));
  if (reg === undefined) throw new Error(`no registration for ${code}`);
  const box = document.createElement("div");
  document.body.append(box);
  const host = fakeHost(box);
  const m = reg.mount(box, mountCtx(code));
  await until(() => box.querySelector(".sq-lazy") === null && box.querySelector("[data-busy]") === null, 2000);
  await flush(20);
  m.unmount();
  host.unregister();
  box.remove();
  await flush(5);
}

describe("open/close leaves no DOM node behind (every pack code)", () => {
  it.each(CODES)(`%s: zero net elements after ${CYCLES} open/close cycles`, { timeout: 60_000 }, async (code) => {
    await openClose(code); // warm the lazy chunk and module-level caches
    const before = count();
    for (let i = 0; i < CYCLES; i += 1) await openClose(code);
    expect(count() - before).toBe(0);
    expect(document.body.childElementCount).toBe(0);
  });
});
