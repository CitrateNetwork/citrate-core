// =====================================================================
// citrate-core: the menu-bar (tray) setting (L3-WP16 part b; Rust: src-tauri/src/lanes/l3/tray.rs)
//
// Mirrors `TrayPrefs` (serde camelCase, unknown fields refused). Data source (Rule 7): the
// Rust-owned file <app local data>/notify/tray.json through tray_prefs_get / tray_prefs_set;
// default on (owner, 2026-11-30). This module keeps no copy of its own.
// =====================================================================

export interface TrayPrefs {
  /** "Keep running in the menu bar": closing the window hides it and everything keeps running. */
  keepRunning: boolean;
}

/** The event core emits when the tray's Inbox item is chosen. */
export const OPEN_INBOX_EVENT = "tray://open-inbox";

/** The count the tray menu shows: whole, non-negative, never a title. */
export function trayCount(waiting: number): number {
  return Number.isFinite(waiting) && waiting > 0 ? Math.floor(waiting) : 0;
}
