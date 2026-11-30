// L7-WP08 part d (AR-E9.1; L7-WP12 copy rule): how a link to a machine is protected, in words.
//
// Data source (Rule 7): the `LinkSecurity` value core reports (`net_status.meshLinkSecurity`, and
// `MachineView.linkSecurity` once `net_machines` lands). The badge invents nothing: one fixed
// phrase per value, and the colour only repeats what the words say. While PQ claims are held
// (release/flags.json PQC_CLAIMS_ALLOWED = false, L0-WP12 copy lint) no value claims post-quantum:
// `pq-hybrid-e2e` under-claims as "Encrypted end to end", and classical links say plainly that
// they are not post-quantum.
import type { CSSProperties } from "react";
import type { LinkSecurity } from "../bridge/lanes/l7";

/** The only words each value may be shown with (L7 section 3.2, L7-WP12 step 4). */
export const LINK_SECURITY_TEXT: Record<LinkSecurity, string> = {
  "pq-hybrid-e2e": "Encrypted end to end",
  "classical-e2e": "Encrypted, not post-quantum",
  "terminated-at-provider": "Encrypted to Cloudflare, readable there",
  none: "No secured link",
};

const TONE: Record<LinkSecurity, string> = {
  "pq-hybrid-e2e": "var(--ok)",
  "classical-e2e": "var(--warn)",
  "terminated-at-provider": "var(--warn)",
  none: "var(--tx-3)",
};

const pill: CSSProperties = {
  display: "inline-flex",
  alignItems: "center",
  gap: 6,
  fontSize: 11.5,
  lineHeight: 1.4,
  padding: "2px 8px",
  borderRadius: 999,
  border: "1px solid var(--line-strong)",
  color: "var(--tx-2)",
};

export function LinkSecurityBadge({ security }: { security: LinkSecurity }) {
  return (
    <span data-link-security={security} style={pill}>
      <span aria-hidden="true" style={{ width: 7, height: 7, borderRadius: 999, background: TONE[security] }} />
      {LINK_SECURITY_TEXT[security]}
    </span>
  );
}
