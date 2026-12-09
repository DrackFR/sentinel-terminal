// Renderers owned by SPEC-0016 (§4.5): Table, TimeSeries, Kpi, Text, Bar, Line, Radar, Choropleth.
import type { OutputRenderer } from "../contracts";
import { KPI_RENDERER } from "./kpi";
import { TABLE_RENDERER } from "./table";
import { TEXT_RENDERER } from "./text";

export const PACK_RENDERERS: readonly OutputRenderer[] = [TABLE_RENDERER, KPI_RENDERER, TEXT_RENDERER];
