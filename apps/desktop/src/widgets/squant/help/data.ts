// Help Center data access: the catalogue (`studio.examples.list/get`), dataset states
// (`catalog.datasets`), projects (`studio.project.list`) and the `sq` API corpus
// (`studio.docs.sq_api`). Lists are memoised per Help Center mount; nothing is hard-coded here.
import type { DatasetInfo, ExampleDataset, ExampleDef, ProjectSummary, SqApiModule } from "../shared/dto";
import type { SquantClient } from "../shared/squant-client";

export interface HelpData {
  examples(): Promise<readonly ExampleDef[]>;
  example(id: string): Promise<ExampleDef>;
  datasets(): Promise<readonly DatasetInfo[]>;
  projects(): Promise<readonly ProjectSummary[]>;
  sqApi(): Promise<readonly SqApiModule[]>;
}

export function createHelpData(client: SquantClient): HelpData {
  let examples: Promise<readonly ExampleDef[]> | undefined;
  let datasets: Promise<readonly DatasetInfo[]> | undefined;
  let sqApi: Promise<readonly SqApiModule[]> | undefined;
  return {
    examples: () => (examples ??= client.control<readonly ExampleDef[]>("studio.examples.list", {})),
    example: (id) => client.control<ExampleDef>("studio.examples.get", { example_id: id }),
    datasets: () => (datasets ??= client.control<readonly DatasetInfo[]>("catalog.datasets", {}).catch(() => [])),
    // Projects change when examples are added, so they are never memoised.
    projects: () => client.control<readonly ProjectSummary[]>("studio.project.list", {}),
    sqApi: () => (sqApi ??= client.control<readonly SqApiModule[]>("studio.docs.sq_api", {})),
  };
}

export type DatasetState = "available" | "demo data only" | "unavailable" | "unknown dataset";

/**
 * State of one required dataset, from the dataset catalogue only (the example's own flag is never
 * used). On the demo client every catalogued dataset is a deterministic fixture, so it reads
 * `demo data only`; on a real client the catalogue's live state is shown. An id the catalogue does
 * not know reads `unknown dataset`.
 */
export function datasetState(ds: ExampleDataset, catalog: readonly DatasetInfo[], demo: boolean): { state: DatasetState; title: string | undefined } {
  const info = catalog.find((c) => c.id === ds.id);
  if (info === undefined) return { state: "unknown dataset", title: undefined };
  return { state: demo ? "demo data only" : info.state, title: info.title };
}

/** Optional reading-time estimate carried by tutorial fixtures (`minutes`), if present. */
export function tutorialMinutes(ex: ExampleDef): number | undefined {
  const v = (ex as unknown as Record<string, unknown>)["minutes"];
  return typeof v === "number" && Number.isFinite(v) && v > 0 ? v : undefined;
}

/** Optional level carried by tutorial fixtures (`level`: Beginner / Intermediate / Advanced), if present. */
export function tutorialLevel(ex: ExampleDef): string | undefined {
  const v = (ex as unknown as Record<string, unknown>)["level"];
  return typeof v === "string" && v !== "" ? v : undefined;
}
