// created: 2026-11-29 | branch: feat/v60-l6-wp09-registry-search
// author: Larry Klosowski (L6 lane, L6-WP09)
// status: active
//
// L6-WP09: the member-facing text of each trust badge (core `mcp_catalog::TrustBadge`). Only a
// pinned or signed source is ever "Verified"; a registry search result in neither says so.
import type { TrustBadge } from "../../bridge/lanes/l6";

const TEXT: Record<TrustBadge, string> = {
  verified_brand: "Verified brand server",
  curated: "Reviewed by Citrate",
  registry_unreviewed: "Unreviewed · official MCP Registry",
  member_added: "Added by you",
};

/** The badge label for `t`. */
export function badgeText(t: TrustBadge): string {
  return TEXT[t];
}
