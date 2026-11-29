// L6 bridge impl, SIM (web/dev): `bridge.mcpCatalog` in the browser preview (src/bridge/lanes/l6.ts).
// The preview has no backend for L6, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { McpCatalogDomain } from "../lanes/l6";
import type { SimHost } from "./index";
import { Unavailable } from "../types";

const WHY = "webhook endpoints are saved by the desktop app, with their secrets in its keychain";

export function simMcpCatalog(_host: SimHost): McpCatalogDomain {
  const no = (op: string) => async (): Promise<never> => {
    throw new Unavailable("mcpCatalog", op, WHY);
  };
  return {
    webhooksList: no("webhooksList"),
    webhookAdd: no("webhookAdd"),
    webhookRemove: no("webhookRemove"),
  };
}
