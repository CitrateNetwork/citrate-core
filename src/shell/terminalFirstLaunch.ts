// created: 2026-11-30 | branch: feat/v60-l0-wp10y-terminal-first-launch
// author: Larry Klosowski (L0 lane, L0-WP10y for L1-WP21 part b2; Claude Opus 5.5)
// status: active
//
// Hermes terminal commands are off by default (owner 2026-10-19). One exception (L1-WP21): on the
// first launch of a new install whose first run granted the default workspace folder, the switch
// starts on. Data source (Rule 7): workspace_default_status (L1-WP21c, read only: the grant document
// and the first-run record) and whether the saved state already holds a choice.
import type { WorkspaceStatus } from "../bridge/lanes/l1";

/** The switch's first-launch value: `true` when no choice is stored and the first run granted the
 *  workspace folder; `null` (leave it as it is) in every other case. */
export function firstLaunchTerminal(choiceStored: boolean, status: WorkspaceStatus | null): true | null {
  if (choiceStored || !status) return null;
  return status.granted && status.freshDefault ? true : null;
}

/** Apply the first-launch value for a Store whose saved state held no choice: read the workspace
 *  status and set the switch on when the first run granted the folder. Quiet on any failure (an
 *  older core, the web preview): the switch stays as loaded. */
export async function applyFirstLaunchTerminal(
  read: () => Promise<WorkspaceStatus>,
  set: (on: boolean) => void,
): Promise<void> {
  let status: WorkspaceStatus | null = null;
  try {
    status = await read();
  } catch {
    return;
  }
  if (firstLaunchTerminal(false, status) === true) set(true);
}
