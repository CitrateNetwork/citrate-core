// created: 2026-11-29 | branch: feat/v60-l6-wp11a-marketplace-tabs
// author: Larry Klosowski (L6 lane, L6-WP11a)
// status: active
//
// L6-WP11a: Marketplace › Models. The model listings of the signed Store catalog (StoreCatalog.tsx,
// core `store_catalog`); every catalog state and the install sheet are the Store's own.
import { StoreCatalog } from "../StoreCatalog";

export function ModelsTab() {
  return <StoreCatalog kinds={["model"]} />;
}
