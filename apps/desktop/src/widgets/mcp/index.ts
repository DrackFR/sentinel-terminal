// MCP pack (parity batch X). Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1);
// no shared index is edited. The panel drives the host's MCP bridge through `mcp.manage` (Rule S4).
import type { WidgetRegistration } from "../../registry/contracts";
import { createMcpApi, mountMcpWith } from "./panel";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["MCP"], title: "MCP server", supportedAssetClasses: [], dataFeed: false, mount: (c, ctx) => mountMcpWith(c, ctx, createMcpApi()) },
];
