// Renderers owned by SPEC-0016 (§4.5): Table, TimeSeries, Kpi, Text, Bar, Line, Radar, Choropleth.
import type { OutputRenderer } from "../contracts";
import { BAR_RENDERER } from "./bar";
import { CHOROPLETH_RENDERER } from "./choropleth";
import { KPI_RENDERER } from "./kpi";
import { LINE_RENDERER } from "./line";
import { RADAR_RENDERER } from "./radar";
import "./renderers.css";
import { TABLE_RENDERER } from "./table";
import { TEXT_RENDERER } from "./text";
import { TIMESERIES_RENDERER } from "./timeseries";

export const PACK_RENDERERS: readonly OutputRenderer[] = [
  TABLE_RENDERER,
  KPI_RENDERER,
  TEXT_RENDERER,
  TIMESERIES_RENDERER,
  BAR_RENDERER,
  LINE_RENDERER,
  RADAR_RENDERER,
  CHOROPLETH_RENDERER,
];
