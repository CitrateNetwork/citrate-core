// L6 route and surface declarations (planset v060, lanes/L0_INTEGRATION_SEAMS.md 3.5, L0-WP08).
// L6 owns this file (.agentile/v60-ownership.map); no other lane edits it. A screen is declared
// with registerSurfaces([{ route, lane: "L6", render, tab?, register? }]) from ./registry, which
// refuses a built-in, taken or sub-strip route (registry.test.ts fails any lane but L6 here). render
// runs as a component body, so it may call hooks. A tab with no content yet renders NotAvailableYet
// (Rule 1); never import ../PlaceView here (it loads this file). In dev, a hot reload of this file
// registers its routes again and the registry refuses them as taken: reload the page.
//
// marketplace/mcp (L3 lane table 3.2: an L6 route): Marketplace › MCP servers, the catalog tab of
// L6-WP11a (`McpTab`: `mcp_catalog_list` and "Search all" over `mcp_registry_search`). It opens
// in the Marketplace place from a link (Connections › Linear). It carries no tab yet: the
// Marketplace tab strip is L3's (places.v060.test.ts pins it), and L3 adds "MCP servers" there.
//
// marketplace/connected (L6-WP11b, WP19): Marketplace › Connected (`ConnectedTab`, from
// `connectors_list`); Settings › Connections links here. It carries no tab yet: the Marketplace tab
// strip is L3's (places.v060.test.ts pins it), and L3 adds "Connected" there.
import { registerSurfaces } from "./registry";
import { ConnectedTab } from "../../surfaces/marketplace/ConnectedTab";
import { McpTab } from "../../surfaces/marketplace/McpTab";

registerSurfaces([
  {
    route: "marketplace/mcp",
    lane: "L6",
    render: () => <McpTab />,
  },
  {
    route: "marketplace/connected",
    lane: "L6",
    render: () => <ConnectedTab />,
  },
]);
