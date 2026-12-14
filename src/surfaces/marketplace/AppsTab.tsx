// created: 2026-11-29 | branch: feat/v60-l6-wp11a-marketplace-tabs
// author: Larry Klosowski (L6 lane, L6-WP11a)
// status: active
//
// L6-WP11a: Marketplace › Apps. The app, daemon, widget and skill listings of the signed Store
// catalog (StoreCatalog.tsx, core `store_catalog`). MCP servers have their own tab.
import { StoreCatalog } from "../StoreCatalog";

export function AppsTab() {
  return <StoreCatalog kinds={["app", "daemon", "widget", "skill"]} />;
}
