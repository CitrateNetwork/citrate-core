// =====================================================================
// citrate-core: the member's notification choices (L3-WP13 part a; lanes/L3 3.1, FROZEN shapes)
//
// Mirrors src-tauri/src/lanes/l3/notify.rs (serde camelCase). Data source (Rule 7): the Rust-owned
// file <app local data>/notify/prefs.json through notify_prefs_get / notify_prefs_set; this module
// keeps no copy of its own. Quiet hours and the agent ping cap are checked here too, so Settings
// can say what is wrong before saving; Rust checks again and wins.
// =====================================================================

export type NotifyCategory = "agentTask" | "agentPing" | "setup" | "mention" | "node";

export const NOTIFY_CATEGORIES: readonly NotifyCategory[] = ["agentTask", "agentPing", "setup", "mention", "node"];

export interface QuietHours {
  enabled: boolean;
  /** Local time, "HH:MM". */
  start: string;
  end: string;
}

export interface NotifyPrefs {
  enabled: boolean;
  categories: Partial<Record<NotifyCategory, boolean>>;
  quietHours: QuietHours;
  /** 1 to 12; default 4. */
  agentPingsPerHour: number;
}

export type NotifyOutcome =
  | { kind: "shown" | "queuedQuietHours" | "rateLimited" | "suppressedFocused" | "categoryOff" | "permissionDenied" | "unsupported" }
  | { kind: "rejected"; reason: string };

export interface NotifyRequest {
  category: NotifyCategory;
  /** Plain text; Rust cleans it and holds it to 64 characters. */
  title: string;
  /** Plain text; Rust cleans it and holds it to 180 characters. */
  body: string;
  /** An app route (a place or the inbox); anything else is rejected. */
  route: string;
  /** Source-scoped key, "<sourceId>:<key>". */
  itemId: string;
}

export type NotifyPermission = "granted" | "denied" | "notAsked" | "unsupported";

export const AGENT_PINGS_MAX = 12;

const HH_MM = /^([01]\d|2[0-3]):[0-5]\d$/;

/** What is wrong with a set of choices before it is saved, in plain words; empty when fine. */
export function prefsProblems(p: NotifyPrefs): string[] {
  const out: string[] = [];
  if (!HH_MM.test(p.quietHours.start) || !HH_MM.test(p.quietHours.end)) out.push("Quiet hours must be HH:MM, for example 22:00.");
  if (!Number.isInteger(p.agentPingsPerHour) || p.agentPingsPerHour < 1 || p.agentPingsPerHour > AGENT_PINGS_MAX) {
    out.push(`Agent notifications per hour must be 1 to ${AGENT_PINGS_MAX}.`);
  }
  return out;
}

/** A category with no saved entry is on (the Rust default for every category). */
export const categoryOn = (p: NotifyPrefs, c: NotifyCategory): boolean => p.categories[c] !== false;
