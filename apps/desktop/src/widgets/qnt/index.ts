// QNT pack (PersonalBB parity batch X): the rule back-tester and grid optimiser. Discovered by registry/bootstrap.ts
// through the `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. Every number comes from the host's
// `sentinel_core::quant::qnt` kernel over stored raw daily bars (`qnt.*` datasets); the UI does no maths (S4).
import type { WidgetRegistration } from "../../registry/contracts";
import { PRICED } from "../core/index";
import "../quantq/quantq.css";
import { mountQnt } from "./views";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["QNT"], title: "Rule back-test and optimiser", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountQnt },
];
