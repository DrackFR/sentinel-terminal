// Capture map of `e2e:shots` (SPEC-0020 §6): app URL, prototype file, viewport, and the selectors
// whose boxes are masked (panel bodies) and whose header strips are compared, per screen.
export interface ShotSpec {
  readonly id: string;
  readonly name: string;
  readonly url: string;
  readonly width: number;
  readonly height: number;
  /** Prototype under docs/design/ui-2.0/screens/, or undefined for overlay-only captures. */
  readonly prototype?: string;
  /** Header strips compared (selector in the app; their boxes clip both captures). */
  readonly appHeaders: string;
  /** Masked bodies in the app and in the prototype. */
  readonly appMask: string;
  readonly protoMask: string;
  /** Whether the launchpad toolbar row (y 32..60) is compared (screen 03 has the app row). */
  readonly toolbar: boolean;
}

export const SHOTS: readonly ShotSpec[] = [
  {
    id: "00",
    name: "components",
    url: "/?demo=1&screen=00",
    width: 1920,
    height: 1080,
    prototype: "00-components.html",
    appHeaders: ".gallery__card > .panel__header",
    appMask: ".gallery__body",
    protoMask: ".kcard > .pb",
    toolbar: true,
  },
  {
    id: "01",
    name: "launchpad",
    url: "/?demo=1",
    width: 1920,
    height: 1080,
    prototype: "01-launchpad.html",
    appHeaders: ".canvas > .panel > .panel__header",
    appMask: ".canvas > .panel > .panel__body, .canvas > .panel > .panel__ftabs, .ui-popover",
    protoMask: ".canvas > .panel > .pb, .canvas > .panel > .ftabs, .canvas > .panel > .toolrow, .menu, .tip",
    toolbar: true,
  },
  {
    id: "02",
    name: "launchpad-ultrawide",
    url: "/?demo=1&screen=02",
    width: 3440,
    height: 1440,
    prototype: "02-launchpad-ultrawide.html",
    appHeaders: ".canvas > .panel > .panel__header",
    appMask: ".canvas > .panel > .panel__body, .canvas > .panel > .panel__ftabs, .ui-popover",
    protoMask: ".canvas > .panel > .pb, .canvas > .panel > .ftabs, .canvas > .panel > .toolrow, .menu, .tip, .popover",
    toolbar: true,
  },
  {
    id: "03",
    name: "new-tab",
    url: "/?demo=1&screen=03",
    width: 1920,
    height: 1080,
    prototype: "03-new-tab.html",
    appHeaders: "",
    appMask: ".nt-page",
    protoMask: "main.nt",
    toolbar: true,
  },
  {
    id: "01",
    name: "overlay-palette",
    url: "/?demo=1&overlay=palette",
    width: 1920,
    height: 1080,
    appHeaders: "",
    appMask: "",
    protoMask: "",
    toolbar: false,
  },
  {
    id: "01",
    name: "overlay-picker",
    url: "/?demo=1&overlay=picker",
    width: 1920,
    height: 1080,
    appHeaders: "",
    appMask: "",
    protoMask: "",
    toolbar: false,
  },
];
