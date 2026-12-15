// L6 bridge impl, SIM (web/dev): `bridge.mcpCatalog` in the browser preview (src/bridge/lanes/l6.ts).
// The preview has no backend for L6, so a member added here throws `Unavailable`
// (src/bridge/types.ts) unless the prototype Store holds an honest answer (Rule 1).
import type { McpCatalogDomain } from "../lanes/l6";
import type { SimHost } from "./index";
import { Unavailable } from "../types";

const WHY = "webhook endpoints are saved by the desktop app, with their secrets in its keychain";
const SEARCH_WHY = "registry search runs in the desktop app, through its checked network client";
const INSTALL_WHY = "MCP servers are installed by the desktop app, into its saved server list";
const CATALOG_WHY = "the MCP catalog is read by the desktop app, which checks its pinned and signed sources";
const CONNECTORS_WHY = "connections are read by the desktop app from its vault and saved servers";
const SIGNIN_WHY = "agent sign-in records live in the desktop app, beside the agents it runs";

export function simMcpCatalog(_host: SimHost): McpCatalogDomain {
  const no = (op: string) => async (): Promise<never> => {
    throw new Unavailable("mcpCatalog", op, WHY);
  };
  const noInstall = (op: string) => async (): Promise<never> => {
    throw new Unavailable("mcpCatalog", op, INSTALL_WHY);
  };
  const signin = (op: string) => async (): Promise<never> => {
    throw new Unavailable("mcpCatalog", op, SIGNIN_WHY);
  };
  return {
    connectorsList: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "connectorsList", CONNECTORS_WHY);
    },
    connectorRevoke: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "connectorRevoke", CONNECTORS_WHY);
    },
    connectorHealth: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "connectorHealth", CONNECTORS_WHY);
    },
    connectorSignIn: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "connectorSignIn", CONNECTORS_WHY);
    },
    // The preview has no core to emit the event: nothing is ever delivered.
    onConnectorsChanged: async () => () => {},
    installStage: noInstall("installStage"),
    installApprove: noInstall("installApprove"),
    mcpCatalogList: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "mcpCatalogList", CATALOG_WHY);
    },
    agentSigninList: signin("agentSigninList"),
    agentSigninStart: signin("agentSigninStart"),
    agentSigninRemove: signin("agentSigninRemove"),
    registrySearch: async (): Promise<never> => {
      throw new Unavailable("mcpCatalog", "registrySearch", SEARCH_WHY);
    },
    webhooksList: no("webhooksList"),
    webhookAdd: no("webhookAdd"),
    webhookRemove: no("webhookRemove"),
    webhookTest: no("webhookTest"),
    webhookDeliveries: no("webhookDeliveries"),
  };
}
