// L7-WP04d (AR-E9.5): the words for core's firewall reading (`net_firewall_hints`, L7-WP04).
//
// Data source (Rule 7): core's answer only. `parseHints` refuses an answer that is not the lane
// shape, whole, so a row is never shown from a reply this build does not understand. A state is
// worded from core's value alone: "Allowed" only for `allowed`, and `unknown` is "Not read", which
// the summary never counts as allowed or as blocked.
import type { FirewallHint } from "../bridge/lanes/l7";

/** One fixed phrase per state. */
export const STATE_TEXT: Record<FirewallHint["state"], string> = {
  allowed: "Allowed",
  blocked: "Blocked",
  unknown: "Not read",
};

const OS: readonly string[] = ["macos", "windows", "linux"];
const PROTO: readonly string[] = ["tcp", "udp"];
const STATE: readonly string[] = ["allowed", "blocked", "unknown"];
const isPort = (n: unknown): n is number => typeof n === "number" && Number.isInteger(n) && n >= 1 && n <= 65535;

function isHint(v: unknown): v is FirewallHint {
  if (typeof v !== "object" || v === null) return false;
  const h = v as Record<string, unknown>;
  const port = h.port;
  const portOk = isPort(port) || (Array.isArray(port) && port.length === 2 && isPort(port[0]) && isPort(port[1]) && port[0] <= port[1]);
  return (
    typeof h.os === "string" &&
    OS.includes(h.os) &&
    typeof h.program === "string" &&
    h.program.length > 0 &&
    portOk &&
    typeof h.proto === "string" &&
    PROTO.includes(h.proto) &&
    typeof h.why === "string" &&
    typeof h.state === "string" &&
    STATE.includes(h.state) &&
    Array.isArray(h.steps) &&
    h.steps.every((s) => typeof s === "string")
  );
}

/** Core's answer as hints, or null when any part of it is not the lane shape. */
export function parseHints(raw: unknown): FirewallHint[] | null {
  if (!Array.isArray(raw) || !raw.every(isHint)) return null;
  return raw;
}

/** "port 30303 (TCP)" or "ports 4211 to 5234 (TCP)". */
export function portText(h: Pick<FirewallHint, "port" | "proto">): string {
  const proto = h.proto.toUpperCase();
  return Array.isArray(h.port) ? `ports ${h.port[0]} to ${h.port[1]} (${proto})` : `port ${h.port} (${proto})`;
}

/** One sentence over all rows. It says all are let in only when every row is `allowed`. */
export function summaryLine(hints: FirewallHint[]): string {
  const total = hints.length;
  if (total === 0) return "Citrate Core has no firewall guidance for this system.";
  const blocked = hints.filter((h) => h.state === "blocked").length;
  const unread = hints.filter((h) => h.state === "unknown").length;
  const steps = "The steps under each one say what to allow.";
  if (blocked === 0 && unread === 0) return `The firewall lets all ${total} in.`;
  if (blocked > 0 && unread > 0) return `The firewall blocks ${blocked} of ${total}, and Citrate Core could not read it for ${unread}. ${steps}`;
  if (blocked > 0) return `The firewall blocks ${blocked} of ${total}. ${steps}`;
  return `Citrate Core could not read the firewall for ${unread} of ${total}. They may be allowed or blocked.`;
}
