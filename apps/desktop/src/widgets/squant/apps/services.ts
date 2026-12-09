// Entry of the `apps` chunk group (SPEC-0016 A1.1): what the Studio chunk group may use of `apps/`,
// injected by the pack entry through `shared/services.ts`.
import type { AppServices } from "../shared/services";
import { mountDotApp } from "./host";
import { findRenderer } from "./renderers";

export const APP_SERVICES: AppServices = {
  mountApp: (container, shell, client) => mountDotApp(container, shell, { client }),
  findRenderer,
};

export { mountDotApp } from "./host";
export { mountWidgetsGallery } from "./gallery";
