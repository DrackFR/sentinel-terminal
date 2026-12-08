// SPEC-0006 §4.4/§4.5: the ipc plug-in surface discovered by `registry/bootstrap.ts`.
// Exports exactly `createDataHubClient` and `resolveIdentity`.
export { createDataHubClient } from "./datahub_client";
export { resolveIdentity } from "./identity";
