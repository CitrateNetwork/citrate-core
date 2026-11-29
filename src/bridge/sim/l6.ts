// L6 bridge impl, SIM (web/dev): `bridge.mcpCatalog` in the browser preview (src/bridge/lanes/l6.ts).
// The preview has no backend for L6, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { McpCatalogDomain } from "../lanes/l6";
import type { SimHost } from "./index";
import { Unavailable } from "../types";

const WHY = "webhook endpoints are saved by the desktop app, with their secrets in its keychain";
const SEARCH_WHY = "registry search runs in the desktop app, through its checked network client";
const INSTALL_WHY = "MCP servers are installed by the desktop app, into its saved server list";

export function simMcpCatalog(_host: SimHost): McpCatalogDomain {
  const no = (op: string) => async (): Promise<never> => {
    throw new Unavailable("mcpCatalog", op, WHY);
  };
  const noInstall = (op: string) => async (): Promise<never> => {
    throw new Unavailable("mcpCatalog", op, INSTALL_WHY);
  };
  return {
    installStage: noInstall("installStage"),
    installApprove: noInstall("installApprove"),
    registrySearch: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "registrySearch", SEARCH_WHY);
    },
    webhooksList: no("webhooksList"),
    webhookAdd: no("webhookAdd"),
    webhookRemove: no("webhookRemove"),
  };
}
