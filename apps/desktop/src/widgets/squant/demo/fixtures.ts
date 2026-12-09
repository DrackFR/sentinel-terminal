// JSON fixtures of the demo client, bundled as raw text (no JSON module resolution needed) and
// parsed once. Shapes follow `squant.functions.v1`, `squant.fields.v1` and the §4.11 corpora.
import type { DatasetInfo, ExampleDef, FieldsCatalog, FunctionsRegistry, SqApiModule } from "../shared/dto";
import datasetsRaw from "./catalog/datasets.json?raw";
import fieldsRaw from "./catalog/fields.json?raw";
import functionsRaw from "./catalog/functions.json?raw";
import examplesRaw from "./examples.json?raw";
import sqApiRaw from "./sq-api.json?raw";

function once<T>(raw: string): () => T {
  let v: T | undefined;
  return () => {
    if (v === undefined) v = JSON.parse(raw) as T;
    return v;
  };
}

export const demoFunctions = once<FunctionsRegistry>(functionsRaw);
export const demoFields = once<FieldsCatalog>(fieldsRaw);
export const demoDatasets = once<readonly DatasetInfo[]>(datasetsRaw);
export const demoExamples = once<readonly ExampleDef[]>(examplesRaw);
export const demoSqApi = once<readonly SqApiModule[]>(sqApiRaw);
